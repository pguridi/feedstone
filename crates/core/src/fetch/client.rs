//! The HTTP client that enforces the fetch limits.

use std::collections::HashSet;
use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use jiff::Timestamp;
use jiff::fmt::rfc2822::DateTimeParser;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, ETAG, HeaderMap, HeaderName,
    IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, LAST_MODIFIED, LOCATION, RANGE, RETRY_AFTER,
};
use reqwest::{Client, ClientBuilder, RequestBuilder, redirect, retry};
use tokio::time::{Instant, timeout, timeout_at};
use url::{Host, Url};

use super::{
    AddressError, FetchError, PartFault, PartRequest, PartResponse, Reach, Request, Response,
    is_private_ip, is_public, is_web,
};

const USER_AGENT: &str = "feedstone/0.1";
/// For the whole fetch: every redirect, a wait before the body, and reading it.
pub(super) const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
/// Nearly all pages name their picture in the first 20 KB, and one of 13 at 285 KB.
const MAX_HEAD: usize = 512 * 1024;
const HEAD_END: &[u8] = b"</head";
/// Podcasts often go through several counters.
const MAX_PART_REDIRECTS: usize = 10;
/// How long a connection may be silent before the server is asked whether it is there, and how long it
/// has to say so.
const PING_AFTER: Duration = Duration::from_secs(10);
const PING_LIMIT: Duration = Duration::from_secs(5);
/// The longest wait that is reported, about 136 years.
const FOREVER: Duration = Duration::from_secs(u32::MAX as u64);
/// How much of a page is searched for its encoding.
const ENCODING_SEARCH_BYTES: usize = 1024;
/// OpenRouter says with it when to ask again, where it sends no `retry-after`.
const RATE_LIMIT_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");
/// The compressions a server may use. Other values of `Content-Encoding` are mistakes, such as
/// `utf-8`, and leave the text readable.
const COMPRESSIONS: [&str; 6] = ["gzip", "x-gzip", "deflate", "br", "zstd", "compress"];

/// Fetches links, refusing every address that is not public unless it was allowed.
pub struct Fetcher {
    allowed_private_hosts: HashSet<(String, u16)>,
    texts: Clients,
    /// For parts of files. Made when the first one is asked, and again after a connection was silent.
    parts: Mutex<Option<Arc<Clients>>>,
    timeout: Duration,
    https_only: bool,
}

/// An answer that has begun.
pub(crate) struct Begun {
    url: Url,
    response: reqwest::Response,
    req: Request,
    /// The end of the time limit, for all that is still to come.
    deadline: Instant,
}

impl Begun {
    /// Loads the rest, as text, once `ready` has ended. The time limit goes on meanwhile: whoever waits
    /// for the end of all requests must not wait for one after the other.
    pub(crate) async fn read_after(
        self,
        ready: impl Future<Output = ()>,
    ) -> Result<Response, FetchError> {
        let ready = timeout_at(self.deadline, ready).await;
        ready.map_err(|_| FetchError::Timeout)?;
        Ok(as_text(self.load(false).await?))
    }

    async fn load(self, only_head: bool) -> Result<Response<Vec<u8>>, FetchError> {
        let (max_bytes, count) = (self.req.max_bytes, self.req.read.as_deref());
        let body = read(self.url, self.response, max_bytes, count, only_head);
        let loaded = timeout_at(self.deadline, body).await;
        loaded.unwrap_or(Err(FetchError::Timeout))
    }
}

struct Clients {
    /// Connects only to public addresses.
    public: Client,
    /// Connects anywhere. Only for `allowed_private_hosts`.
    unrestricted: Client,
}

impl Clients {
    fn new(client: impl Fn() -> ClientBuilder) -> Clients {
        let build = |client: ClientBuilder| client.build().expect("TLS is available");
        Clients {
            public: build(client().dns_resolver(Only {
                is_allowed: is_public,
                names: SystemNames,
            })),
            unrestricted: build(client()),
        }
    }
}

impl Fetcher {
    /// `allowed_private_hosts` holds the host, as `Url::host_str` writes it, and the port of each
    /// private server that the user confirmed. Any request or redirect may then reach it.
    ///
    /// # Panics
    ///
    /// If the system cannot set up TLS.
    pub fn new(allowed_private_hosts: HashSet<(String, u16)>) -> Fetcher {
        Fetcher {
            allowed_private_hosts,
            texts: Clients::new(client),
            parts: Mutex::default(),
            timeout: TIMEOUT,
            https_only: false,
        }
    }

    /// Refuses http, also after a redirect, and sets another time limit for the whole fetch. With
    /// none at all it asks nobody. The allowed private hosts may still use http.
    pub fn https_only(self, timeout: Duration) -> Fetcher {
        Fetcher {
            timeout,
            https_only: true,
            ..self
        }
    }

    /// Whether it may contact a server on a private network, so that an answer does not show that there
    /// is a network outside.
    pub(crate) fn reaches_home(&self) -> bool {
        !self.allowed_private_hosts.is_empty()
    }

    /// Fetches text. It is always UTF-8, even when it still declares another encoding.
    ///
    /// It can be up to three times `max_bytes` long, because the limit is applied before
    /// conversion and one byte of an older encoding can take three in UTF-8.
    pub async fn get(&self, req: Request) -> Result<Response, FetchError> {
        Ok(as_text(self.get_bytes(req).await?))
    }

    /// Like `get`, but the body ends after `</head>`, or after `max_bytes` or 512 KB, without an
    /// error. The rest is not loaded.
    pub async fn get_head(&self, mut req: Request) -> Result<Response, FetchError> {
        req.max_bytes = req.max_bytes.min(MAX_HEAD);
        Ok(as_text(self.load(req, true).await?))
    }

    /// Fetches anything, as the bytes that arrived, under the same rules.
    pub async fn get_bytes(&self, req: Request) -> Result<Response<Vec<u8>>, FetchError> {
        self.load(req, false).await
    }

    async fn load(&self, req: Request, only_head: bool) -> Result<Response<Vec<u8>>, FetchError> {
        self.begin(req).await?.load(only_head).await
    }

    /// Like `get`, but only until the answer begins. Its body is not loaded before `Begun::read_after`.
    pub(crate) async fn begin(&self, req: Request) -> Result<Begun, FetchError> {
        let deadline = Instant::now() + self.timeout;
        let add = |url: &Url, mut request: RequestBuilder| {
            // They describe the copy of the site that was asked. Another site must not learn
            // them, and could wrongly answer that nothing changed.
            if url.origin() == req.url.origin() {
                if let Some(etag) = &req.etag {
                    request = request.header(IF_NONE_MATCH, etag);
                }
                if let Some(last_modified) = &req.last_modified {
                    request = request.header(IF_MODIFIED_SINCE, last_modified);
                }
            }
            request
        };
        let asked = self.follow(&self.texts, &req.url, MAX_REDIRECTS, add);
        let answer = timeout_at(deadline, asked).await;
        let (url, response) = answer.unwrap_or(Err(FetchError::Timeout))?;
        Ok(Begun {
            url,
            response,
            deadline,
            req,
        })
    }

    /// Fetches a part of a file under the same rules, except that it follows more redirects. A status
    /// other than 206 comes without a body, which is not read.
    ///
    /// When no answer begins in a third of the time, it asks once more over a new connection: after
    /// sleep, or when the network changed, the old ones may be silent forever.
    pub async fn get_part(&self, req: PartRequest) -> Result<PartResponse, FetchError> {
        let start = Instant::now();
        let deadline = start + self.timeout;
        let last = req.start.saturating_add((req.len as u64).saturating_sub(1));
        let if_range = req.if_range.as_ref().filter(|tag| !tag.starts_with("W/"));
        let add = |url: &Url, request: RequestBuilder| {
            let request = request
                // The places in a compressed file would be others.
                .header(ACCEPT_ENCODING, "identity")
                .header(RANGE, format!("bytes={}-{last}", req.start));
            match if_range {
                // As in `get_bytes`, only for the site that gave it.
                Some(tag) if url.origin() == req.url.origin() => request.header(IF_RANGE, tag),
                _ => request,
            }
        };
        let ask = async |clients: &Clients, limit| {
            let asked = self.follow(clients, &req.url, MAX_PART_REDIRECTS, &add);
            let answer = timeout_at(limit, asked).await;
            answer.unwrap_or(Err(FetchError::Timeout))
        };
        let mut clients = self.parts();
        let mut answer = ask(&clients, start + self.timeout / 3).await;
        if matches!(answer, Err(FetchError::Timeout)) {
            self.leave(&clients);
            clients = self.parts();
            answer = ask(&clients, deadline).await;
        }
        if matches!(answer, Err(FetchError::Timeout)) {
            self.leave(&clients);
        }
        let (final_url, response) = answer?;
        let headers = response.headers();
        let mut part = PartResponse {
            final_url,
            status: response.status().as_u16(),
            total: None,
            etag: header(headers, ETAG).map(str::to_owned),
            bytes: Vec::new(),
            fault: None,
            retry_after: header(headers, RETRY_AFTER).and_then(wait),
        };
        if part.status == 206 {
            part.total = total(headers, req.start, last);
            part.fault = match part.total {
                Some(total) => {
                    // At most `len`, because `total` checked the range.
                    let length = (last.min(total - 1) - req.start + 1) as usize;
                    read_part(response, length, deadline, &mut part.bytes)
                        .await
                        .err()
                }
                None => Some(PartFault::Unfit),
            };
            if part.fault == Some(PartFault::Broken(FetchError::Timeout)) {
                self.leave(&clients);
            }
        }
        Ok(part)
    }

    /// The host and port of an address on a private network, as `Store::allow_host` takes them. `None`
    /// for a public address, and for a host that is not found. It asks only the DNS.
    pub async fn private_host(&self, url: &Url) -> Option<(String, u16)> {
        if !is_web(url) {
            return None;
        }
        let is_private = match url.host()? {
            Host::Domain(name) => {
                let found = tokio::net::lookup_host((name, 0));
                let found = tokio::time::timeout(self.timeout, found).await;
                only_public(found.ok()?.ok()?).is_err()
            }
            ip => is_private_ip(&ip),
        };
        let place = (url.host_str()?.to_owned(), url.port_or_known_default()?);
        is_private.then_some(place)
    }

    /// The clients for parts. Files are not unpacked: what is packed would not be counted, and has
    /// other places.
    fn parts(&self) -> Arc<Clients> {
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || Arc::new(Clients::new(|| client().no_gzip()));
        parts.get_or_insert_with(new).clone()
    }

    /// Gives up the connections of these clients, so that the next part gets a new one.
    fn leave(&self, silent: &Arc<Clients>) {
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        parts.take_if(|parts| Arc::ptr_eq(parts, silent));
    }

    /// Asks an address and those that it redirects to, and gives the last one with its answer. `add`
    /// completes the request for each. It asks one of them once more when the connection turned out to
    /// be dead before any answer.
    async fn follow(
        &self,
        clients: &Clients,
        first: &Url,
        max_redirects: usize,
        add: impl Fn(&Url, RequestBuilder) -> RequestBuilder,
    ) -> Result<(Url, reqwest::Response), FetchError> {
        let mut url = first.clone();
        let mut may_repeat = true;
        for _ in 0..=max_redirects {
            let client = self.client_for(clients, &url)?;
            // A limit is only looked at after the connection was begun.
            if self.timeout.is_zero() {
                return Err(FetchError::Timeout);
            }
            let ask = || add(&url, client.get(url.clone())).send();
            let mut answer = ask().await;
            if may_repeat && answer.as_ref().is_err_and(is_dead) {
                may_repeat = false;
                answer = ask().await;
            }
            let response = answer.map_err(fetch_error)?;
            let status = response.status().as_u16();
            if !is_redirect(status) {
                return Ok((url, response));
            }
            url = redirect_target(&url, &response).ok_or(FetchError::Status(status))?;
        }
        Err(FetchError::TooManyRedirects)
    }

    /// Picks the client for one request, or refuses the address. An IP address written in the link
    /// never reaches the DNS resolver, so it is checked here.
    fn client_for<'a>(&self, clients: &'a Clients, url: &Url) -> Result<&'a Client, FetchError> {
        if !is_web(url) {
            return Err(FetchError::BadScheme);
        }
        if let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default())
            && self
                .allowed_private_hosts
                .contains(&(host.to_owned(), port))
        {
            return Ok(&clients.unrestricted);
        }
        if self.https_only && url.scheme() != "https" {
            return Err(FetchError::BadScheme);
        }
        match url.host() {
            // What a name leads to is checked by `Only`.
            Some(host) if !is_private_ip(&host) => Ok(&clients.public),
            _ => Err(FetchError::BlockedAddress),
        }
    }
}

/// Leads every name to one server, whatever the scheme or the port, for tests of what only happens at
/// public addresses. An address that is an IP is refused as ever, and so is `private.example`.
#[cfg(any(test, feature = "test-web"))]
impl Fetcher {
    pub fn leading_to(server: SocketAddr, timeout: Duration) -> Fetcher {
        struct To(SocketAddr);
        impl Resolve for To {
            fn resolve(&self, name: Name) -> Resolving {
                let server = self.0;
                if name.as_str() == "private.example" {
                    return Box::pin(async { Err(FetchError::BlockedAddress.into()) });
                }
                Box::pin(async move { Ok(Box::new(std::iter::once(server)) as Addrs) })
            }
        }
        Fetcher {
            timeout,
            texts: Clients {
                public: client().dns_resolver(To(server)).build().unwrap(),
                unrestricted: client().build().unwrap(),
            },
            ..Fetcher::new(HashSet::new())
        }
    }
}

/// Whether an answer with this status only says where to ask instead.
pub(super) fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Where a redirect leads from `url`.
pub(super) fn redirect_target(url: &Url, response: &reqwest::Response) -> Option<Url> {
    let location = response.headers().get(LOCATION)?;
    // Accents may arrive unescaped, which `HeaderValue::to_str` would refuse.
    url.join(std::str::from_utf8(location.as_bytes()).ok()?)
        .ok()
}

/// The settings all clients share.
pub(super) fn client() -> ClientBuilder {
    Client::builder()
        .user_agent(USER_AGENT)
        // Redirects are followed in `follow`, which checks each one.
        .redirect(redirect::Policy::none())
        // A proxy would connect for us and skip the address checks.
        .no_proxy()
        // Only while an answer is awaited. HTTP/2 would use a dead connection for all that follows.
        .http2_keep_alive_interval(PING_AFTER)
        .http2_keep_alive_timeout(PING_LIMIT)
}

/// The settings of a client that knows a password or a key, for one server. It repeats nothing.
pub(super) fn client_with_login(
    address: &Url,
    reach: Reach,
    names: impl Resolve + 'static,
) -> Result<ClientBuilder, AddressError> {
    let is_allowed = reach.check(address)?;
    let client = client()
        .retry(retry::never())
        // Each question gets its own connection. A kept one can have died in sleep, which no limit of time
        // notices: the clock for it stands still meanwhile. It also asks again where the name leads to.
        .pool_max_idle_per_host(0)
        .https_only(address.scheme() == "https");
    Ok(match is_allowed {
        Some(is_allowed) => client.dns_resolver(Only { is_allowed, names }),
        None => client,
    })
}

/// Whether a server did not even answer the pings of HTTP/2. No other time limit is set in the client.
fn is_dead(error: &reqwest::Error) -> bool {
    error.is_timeout() && !error.is_connect()
}

/// Lets names lead only to allowed addresses. The client connects to exactly what this returns, so
/// a second DNS answer cannot replace the checked one.
pub(super) struct Only<Names> {
    pub is_allowed: fn(IpAddr) -> bool,
    pub names: Names,
}

impl<Names: Resolve> Resolve for Only<Names> {
    fn resolve(&self, name: Name) -> Resolving {
        let is_allowed = self.is_allowed;
        let found = self.names.resolve(name);
        Box::pin(async move {
            let addresses = only(is_allowed, found.await?)?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// Asks the system where a name leads.
pub(super) struct SystemNames;

impl Resolve for SystemNames {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((name.as_str(), 0)).await?;
            Ok(Box::new(addresses.collect::<Vec<_>>().into_iter()) as Addrs)
        })
    }
}

fn only_public(addresses: impl Iterator<Item = SocketAddr>) -> Result<Vec<SocketAddr>, FetchError> {
    only(is_public, addresses)
}

/// Drops the addresses that are not allowed, and refuses an answer that has no others.
fn only(
    is_allowed: fn(IpAddr) -> bool,
    addresses: impl Iterator<Item = SocketAddr>,
) -> Result<Vec<SocketAddr>, FetchError> {
    let (allowed, blocked): (Vec<_>, Vec<_>) =
        addresses.partition(|address| is_allowed(address.ip()));
    if allowed.is_empty() && !blocked.is_empty() {
        return Err(FetchError::BlockedAddress);
    }
    Ok(allowed)
}

/// Turns a client error into ours, finding the refusal of `Only` inside it.
pub(super) fn fetch_error(error: reqwest::Error) -> FetchError {
    let mut cause: Option<&(dyn Error + 'static)> = Some(&error);
    while let Some(current) = cause {
        if let Some(ours) = current.downcast_ref::<FetchError>() {
            return *ours;
        }
        cause = current.source();
    }
    if error.is_timeout() {
        FetchError::Timeout
    } else {
        FetchError::Network
    }
}

fn as_text(response: Response<Vec<u8>>) -> Response {
    Response {
        body: decode(&response.body, response.content_type.as_deref()),
        final_url: response.final_url,
        status: response.status,
        content_type: response.content_type,
        etag: response.etag,
        last_modified: response.last_modified,
        retry_after: response.retry_after,
    }
}

/// Where the head of a page ends, looking only from `from` on. `</header>` is another tag.
fn head_end(body: &[u8], from: usize) -> Option<usize> {
    let ends = |part: &[u8]| {
        let (name, after) = part.split_at(HEAD_END.len());
        name.eq_ignore_ascii_case(HEAD_END)
            && (after[0].is_ascii_whitespace() || matches!(after[0], b'>' | b'/'))
    };
    let length = HEAD_END.len() + 1;
    let start = body[from..].windows(length).position(ends)?;
    Some(from + start + length)
}

/// Reads an answer. `count` gets every byte of the body that arrives, after unpacking.
pub(super) async fn read(
    mut final_url: Url,
    mut response: reqwest::Response,
    max_bytes: usize,
    count: Option<&AtomicU64>,
    only_head: bool,
) -> Result<Response<Vec<u8>>, FetchError> {
    let mut body = Vec::new();
    if response.status().is_success() {
        // The client removes this header when it decompresses, so what is left was not decoded.
        if is_compressed(response.headers()) {
            return Err(FetchError::Network);
        }
        // Saves a download when the server admits the size. The count below is the real limit.
        let is_too_large = |length| length > max_bytes as u64;
        if !only_head && response.content_length().is_some_and(is_too_large) {
            return Err(FetchError::TooLarge);
        }
        // Chunks arrive decompressed, so a small file that expands is stopped too.
        while let Some(chunk) = response.chunk().await.map_err(fetch_error)? {
            if let Some(count) = count {
                count.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            let room = max_bytes - body.len();
            if !only_head && chunk.len() > room {
                return Err(FetchError::TooLarge);
            }
            // The mark may have begun in the chunk before.
            let from = body.len().saturating_sub(HEAD_END.len());
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if only_head {
                let end = head_end(&body, from);
                body.truncate(end.unwrap_or(max_bytes));
                if end.is_some() || body.len() == max_bytes {
                    break;
                }
            }
        }
    }
    // Neither call can fail for an http or https link.
    let _ = final_url.set_username("");
    let _ = final_url.set_password(None);
    let headers = response.headers();
    let owned = |name| header(headers, name).map(str::to_owned);
    Ok(Response {
        final_url,
        status: response.status().as_u16(),
        body,
        content_type: owned(CONTENT_TYPE),
        etag: owned(ETAG),
        last_modified: owned(LAST_MODIFIED),
        retry_after: header(headers, RETRY_AFTER).and_then(wait),
    })
}

/// What arrives of a body in this time, up to `max_bytes`. An error only ends it.
pub(super) async fn start_of_body(
    response: &mut reqwest::Response,
    max_bytes: usize,
    time: Duration,
    count: Option<&AtomicU64>,
) -> Vec<u8> {
    let mut start = Vec::new();
    let fill = async {
        while start.len() < max_bytes
            && let Ok(Some(chunk)) = response.chunk().await
        {
            if let Some(count) = count {
                count.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            let room = max_bytes - start.len();
            start.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
    };
    let _ = timeout(time, fill).await;
    start
}

/// The length of the whole file, if the answer says that it holds just the bytes from `start` to `last`
/// of it, or to its end.
fn total(headers: &HeaderMap, start: u64, last: u64) -> Option<u64> {
    if is_compressed(headers) {
        return None;
    }
    let (unit, range) = header(headers, CONTENT_RANGE)?.split_once(' ')?;
    let (range, total) = range.split_once('/')?;
    let (from, to) = range.split_once('-')?;
    let total = number(total)?;
    let is_fit = unit.eq_ignore_ascii_case("bytes")
        && number(from)? == start
        && start < total
        && number(to)? == last.min(total - 1);
    is_fit.then_some(total)
}

/// Digits only: `parse` would also take a sign.
fn number(text: &str) -> Option<u64> {
    is_number(text).then(|| text.parse().ok())?
}

/// Adds exactly `length` bytes to `bytes`. After an error, those that came before it are there.
async fn read_part(
    mut response: reqwest::Response,
    length: usize,
    deadline: Instant,
    bytes: &mut Vec<u8>,
) -> Result<(), PartFault> {
    bytes.reserve_exact(length);
    let next = async |response: &mut reqwest::Response| {
        let chunk = timeout_at(deadline, response.chunk()).await;
        let chunk = chunk.map_or(Err(FetchError::Timeout), |chunk| chunk.map_err(fetch_error));
        chunk.map_err(PartFault::Broken)
    };
    while let Some(chunk) = next(&mut response).await? {
        let fitting = chunk.len().min(length - bytes.len());
        bytes.extend_from_slice(&chunk[..fitting]);
        if fitting < chunk.len() {
            return Err(PartFault::Unfit);
        }
    }
    match bytes.len() == length {
        true => Ok(()),
        false => Err(PartFault::Broken(FetchError::Network)),
    }
}

fn is_compressed(headers: &HeaderMap) -> bool {
    headers
        .get_all(CONTENT_ENCODING)
        .iter()
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b','))
        .map(<[u8]>::trim_ascii)
        .any(|encoding| {
            COMPRESSIONS
                .iter()
                .any(|name| encoding.eq_ignore_ascii_case(name.as_bytes()))
        })
}

fn header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

/// How long an AI asks us to wait. `retry-after` comes first, as OpenRouter says.
pub(super) fn asked_wait(headers: &HeaderMap) -> Option<Duration> {
    let retry_after = header(headers, RETRY_AFTER).and_then(wait);
    retry_after.or_else(|| header(headers, RATE_LIMIT_RESET).and_then(wait_until))
}

/// Reads a time in seconds or milliseconds since 1970. One in the past means no wait, and one that is too
/// far to count becomes `FOREVER`.
fn wait_until(time: &str) -> Option<Duration> {
    /// As seconds in the year 5138, as milliseconds in 1973.
    const FIRST_IN_MILLIS: u64 = 100_000_000_000;
    if !is_number(time) {
        return None;
    }
    let time = match time.parse().unwrap_or(u64::MAX) {
        seconds @ ..FIRST_IN_MILLIS => Duration::from_secs(seconds),
        millis => Duration::from_millis(millis),
    };
    let now = Timestamp::now().duration_since(Timestamp::UNIX_EPOCH);
    let now = now.try_into().unwrap_or(Duration::ZERO);
    Some(time.saturating_sub(now).min(FOREVER))
}

/// Digits only. It can still be too large for any type.
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit())
}

/// Reads `Retry-After`: seconds, or a date. What is too long to count becomes `FOREVER`.
fn wait(value: &str) -> Option<Duration> {
    if is_number(value) {
        let seconds = value.parse::<u32>();
        return Some(seconds.map_or(FOREVER, |seconds| Duration::from_secs(seconds.into())));
    }
    let parser = DateTimeParser::new();
    let Ok(until) = parser.parse_timestamp(value) else {
        // The last hours of the year 9999 are more than a `Timestamp` can hold. The day of the week
        // is another one in the year before.
        let date = value.split_once(", ").map_or(value, |(_, date)| date);
        let year_before = date.replace(" 9999 ", " 9998 ");
        let is_date = year_before != date && parser.parse_timestamp(&year_before).is_ok();
        return is_date.then_some(FOREVER);
    };
    // A date in the past is negative, and means no wait.
    Some(
        until
            .duration_since(Timestamp::now())
            .try_into()
            .unwrap_or(Duration::ZERO),
    )
}

/// Turns bytes into text. A byte order mark wins, then the header, then an XML declaration, then
/// a `meta` tag unless the content type is XML or JSON. Without any, XML and JSON are UTF-8, and
/// other text is guessed.
pub(crate) fn decode(body: &[u8], content_type: Option<&str>) -> String {
    let content_type = content_type.unwrap_or_default().to_ascii_lowercase();
    let start = &body[..body.len().min(ENCODING_SEARCH_BYTES)];
    let start = String::from_utf8_lossy(start).to_ascii_lowercase();
    let xml = start.trim_start().strip_prefix("<?xml");
    let is_data = content_type.contains("xml") || content_type.contains("json");
    // Old XHTML pages also start like XML, so that counts only when nobody says HTML.
    let is_utf8 = is_data || (xml.is_some() && !content_type.contains("html"));

    let in_xml = || {
        xml.and_then(|xml| value(&attributes(xml).0, "encoding"))
            .and_then(|label| Encoding::for_label(label.as_bytes()))
    };
    let in_meta = || {
        if is_data {
            None
        } else {
            declared_in_html(&start)
        }
    };
    let encoding = declared(&content_type)
        // Text we could read as ASCII is not UTF-16, whatever it says.
        .or_else(|| in_xml().or_else(in_meta).map(Encoding::output_encoding))
        .unwrap_or_else(|| if is_utf8 { UTF_8 } else { guess(body) });
    encoding.decode(body).0.into_owned()
}

/// Chooses UTF-8 unless more of the special characters are broken than valid. Characters outside
/// ASCII are counted, not bytes, because an old page in Windows-1252 is mostly valid ASCII.
fn guess(body: &[u8]) -> &'static Encoding {
    let (mut valid, mut broken) = (0, 0);
    for chunk in body.utf8_chunks() {
        valid += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
        broken += usize::from(!chunk.invalid().is_empty());
    }
    if valid >= broken { UTF_8 } else { WINDOWS_1252 }
}

/// Finds the encoding a `meta` tag declares in lower-case HTML. It reads tags one by one, as
/// browsers do before parsing, so comments and the values of other attributes do not count.
fn declared_in_html(mut html: &str) -> Option<&'static Encoding> {
    while let Some(at) = html.find('<') {
        html = &html[at + 1..];
        if html.starts_with("!--") {
            // `<!-->` is a whole comment, so its dashes may also be the closing ones.
            html = html[1..].split_once("-->")?.1;
            continue;
        }
        let (name, rest) = split_before(html, |c| !c.is_ascii_alphanumeric());
        if name.is_empty() {
            continue; // a closing tag, a doctype or plain text
        }
        let (attributes, rest) = attributes(rest);
        html = rest;
        if name == "meta"
            && let Some(encoding) = declared_in_meta(&attributes)
        {
            return Some(encoding);
        }
    }
    None
}

fn declared_in_meta(attributes: &[(&str, &str)]) -> Option<&'static Encoding> {
    if let Some(label) = value(attributes, "charset") {
        return Encoding::for_label(label.as_bytes());
    }
    if value(attributes, "http-equiv")? != "content-type" {
        return None;
    }
    declared(value(attributes, "content")?)
}

/// The value of an attribute. The first one counts when a name repeats.
fn value<'a>(attributes: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(found, _)| *found == name)
        .map(|(_, value)| *value)
}

/// Splits the rest of a tag into its attributes and what follows the tag.
fn attributes(mut tag: &str) -> (Vec<(&str, &str)>, &str) {
    let mut attributes = Vec::new();
    loop {
        tag = tag.trim_start_matches(|c: char| c.is_whitespace() || "/=".contains(c));
        if let Some(rest) = tag.strip_prefix('>') {
            return (attributes, rest);
        }
        let (name, rest) = split_before(tag, |c| c.is_whitespace() || "/=>".contains(c));
        if name.is_empty() {
            return (attributes, rest); // the text ended inside the tag
        }
        let (value, rest) = match rest.trim_start().strip_prefix('=').map(str::trim_start) {
            None => ("", rest),
            Some(value) => match value.chars().next() {
                Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).unwrap_or(("", "")),
                _ => split_before(value, |c| c.is_whitespace() || c == '>'),
            },
        };
        attributes.push((name, value));
        tag = rest;
    }
}

/// Finds `charset=encoding` in a lower-case content type.
fn declared(content_type: &str) -> Option<&'static Encoding> {
    content_type.split("charset").skip(1).find_map(|rest| {
        let value = rest.trim_start().strip_prefix('=')?.trim_start();
        let label = value.trim_start_matches(['"', '\'']);
        let (label, _) = split_before(label, |c| c.is_whitespace() || "\"';".contains(c));
        Encoding::for_label(label.as_bytes())
    })
}

/// Splits before the first character that matches, or at the end.
fn split_before(text: &str, matches: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(matches).unwrap_or(text.len()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::net::{TcpListener, TcpStream};
    use wiremock::matchers::{any, header_exists, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[test]
    fn a_mixed_dns_answer_keeps_only_its_public_addresses() {
        let answer = |ips: &[&str]| {
            let addresses: Vec<SocketAddr> = ips
                .iter()
                .map(|ip| SocketAddr::new(ip.parse().unwrap(), 0))
                .collect();
            only_public(addresses.into_iter())
        };
        assert_eq!(
            answer(&["10.0.0.1", "1.1.1.1", "::1", "2606:4700::1111"]),
            answer(&["1.1.1.1", "2606:4700::1111"]),
        );
        assert_eq!(answer(&["1.1.1.1"]).unwrap().len(), 1);
        assert_eq!(
            answer(&["10.0.0.1", "::1"]),
            Err(FetchError::BlockedAddress)
        );
        assert_eq!(answer(&[]), Ok(vec![]));
    }

    /// A line to a server that goes silent for all connections that there are, as after sleep. New ones
    /// work. Counts them.
    struct Line {
        url: Url,
        sleeps: Arc<AtomicUsize>,
        connections: Arc<AtomicUsize>,
    }

    impl Line {
        async fn to(server: &MockServer) -> Line {
            let to = *server.address();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let line = Line {
                url: url.parse().unwrap(),
                sleeps: Arc::default(),
                connections: Arc::default(),
            };
            let (sleeps, connections) = (line.sleeps.clone(), line.connections.clone());
            tokio::spawn(async move {
                loop {
                    let (near, _) = listener.accept().await.unwrap();
                    connections.fetch_add(1, Ordering::SeqCst);
                    let far = TcpStream::connect(to).await.unwrap();
                    let (near, far) = (near.into_split(), far.into_split());
                    for (from, to) in [(near.0, far.1), (far.0, near.1)] {
                        tokio::spawn(carry(from, to, sleeps.clone()));
                    }
                }
            });
            line
        }

        fn sleep(&self) {
            self.sleeps.fetch_add(1, Ordering::SeqCst);
        }

        fn fetcher(&self, timeout: Duration, client: fn() -> ClientBuilder) -> Fetcher {
            let port = self.url.port().unwrap();
            Fetcher {
                timeout,
                texts: Clients::new(client),
                parts: Mutex::new(Some(Arc::new(Clients::new(client)))),
                ..Fetcher::new(HashSet::from([("127.0.0.1".to_owned(), port)]))
            }
        }
    }

    async fn carry(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, sleeps: Arc<AtomicUsize>) {
        let start = sleeps.load(Ordering::SeqCst);
        let mut bytes = vec![0; 65_536];
        while let Ok(length @ 1..) = from.read(&mut bytes).await {
            if sleeps.load(Ordering::SeqCst) != start {
                // It stays open, so that nobody hears of it.
                std::future::pending::<()>().await;
            }
            if to.write_all(&bytes[..length]).await.is_err() {
                return;
            }
        }
    }

    /// A server with a file, of which it sends parts, and texts.
    async fn a_server() -> MockServer {
        let server = MockServer::start().await;
        let part = ResponseTemplate::new(206)
            .insert_header("content-range", "bytes 0-1/2")
            .set_body_string("ab");
        let file = Mock::given(header_exists("range")).respond_with(part);
        file.mount(&server).await;
        let text = Mock::given(any()).respond_with(ResponseTemplate::new(200));
        text.with_priority(9).mount(&server).await;
        server
    }

    fn text_at(url: &Url) -> Request {
        Request {
            url: url.clone(),
            max_bytes: 10,
            etag: None,
            last_modified: None,
            read: None,
        }
    }

    /// Asks for pings soon, so that the test need not wait.
    fn http2() -> ClientBuilder {
        client()
            .http2_prior_knowledge()
            .http2_keep_alive_interval(Duration::from_secs(1))
            .http2_keep_alive_timeout(Duration::from_secs(1))
    }

    #[tokio::test]
    async fn after_sleep_a_part_comes_over_a_new_connection() {
        let ask_twice = async |client| {
            let server = a_server().await;
            let line = Line::to(&server).await;
            let fetcher = line.fetcher(Duration::from_secs(3), client);
            for _ in 0..2 {
                let request = PartRequest {
                    url: line.url.clone(),
                    start: 0,
                    len: 2,
                    if_range: None,
                };
                let part = fetcher.get_part(request).await.map_err(|_| "no answer");
                assert_eq!(part.unwrap().bytes, b"ab");
                line.sleep();
            }
        };
        // With the usual pings, which come too late to help.
        let slow_http2 = || client().http2_prior_knowledge();
        tokio::join!(ask_twice(client), ask_twice(slow_http2));
    }

    #[tokio::test]
    async fn after_sleep_a_feed_comes_over_a_new_connection_of_http2() {
        let server = a_server().await;
        let line = Line::to(&server).await;
        let fetcher = line.fetcher(TIMEOUT, http2);
        for expected in [1, 2] {
            let answer = fetcher.get(text_at(&line.url)).await;
            assert_eq!(answer.map(|answer| answer.status).ok(), Some(200));
            assert_eq!(line.connections.load(Ordering::SeqCst), expected);
            line.sleep();
        }
    }

    /// The clock of a client stands still while a Mac sleeps, so no limit of time helps.
    #[tokio::test]
    async fn after_sleep_a_login_goes_over_a_new_connection() {
        let ask_twice = async |change: fn(ClientBuilder) -> ClientBuilder| {
            let server = a_server().await;
            let line = Line::to(&server).await;
            let client = client_with_login(&line.url, Reach::ThisComputer, SystemNames);
            let client = change(client.unwrap()).build().unwrap();
            for _ in 0..2 {
                let asked = client.post(line.url.clone()).body("{}").send();
                let answer = timeout(Duration::from_secs(3), asked).await;
                assert!(answer.is_ok_and(|answer| answer.is_ok()));
                line.sleep();
            }
        };
        tokio::join!(
            ask_twice(|client| client),
            ask_twice(ClientBuilder::http2_prior_knowledge)
        );
    }

    /// How a server of HTTP/2 can say that it did not work on a request.
    #[derive(Clone, Copy, Debug)]
    enum TurnsAway {
        /// It ends the stream with REFUSED_STREAM.
        Request,
        /// It ends the connection with GOAWAY, and says that it began no stream.
        Connection,
    }

    /// Speaks just enough HTTP/2 to turn away each request, and counts them.
    async fn turn_away(
        how: TurnsAway,
        mut stream: TcpStream,
        requests: Arc<AtomicUsize>,
    ) -> std::io::Result<()> {
        const HEADERS: u8 = 1;
        // The greeting of the client. The answer is an empty SETTINGS.
        stream.read_exact(&mut [0; 24]).await?;
        stream.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).await?;
        loop {
            let mut head = [0; 9];
            stream.read_exact(&mut head).await?;
            let [a, b, c, kind, _, id @ ..] = head;
            let mut rest = vec![0; u32::from_be_bytes([0, a, b, c]) as usize];
            stream.read_exact(&mut rest).await?;
            if kind != HEADERS {
                continue;
            }
            requests.fetch_add(1, Ordering::SeqCst);
            let answer = match how {
                TurnsAway::Request => [&[0, 0, 4, 3, 0], &id[..], &[0, 0, 0, 7]].concat(),
                TurnsAway::Connection => [&[0, 0, 8, 7, 0][..], &[0; 12]].concat(),
            };
            stream.write_all(&answer).await?;
        }
    }

    async fn turning_away(how: TurnsAway) -> (Url, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(turn_away(how, stream, count.clone()));
            }
        });
        (url.parse().unwrap(), requests)
    }

    /// Without being told not to, the client would ask again by itself, unseen by who counts the money.
    #[tokio::test]
    async fn a_question_with_a_login_goes_out_once() {
        let mut counts = Vec::new();
        for how in [TurnsAway::Request, TurnsAway::Connection] {
            let (url, requests) = turning_away(how).await;
            let client = client_with_login(&url, Reach::ThisComputer, SystemNames).unwrap();
            let client = client.http2_prior_knowledge().build().unwrap();
            let asked = client.post(url).body("{}").send();
            let answer = timeout(Duration::from_secs(5), asked).await;
            assert!(answer.unwrap().is_err(), "{how:?}");
            counts.push(requests.load(Ordering::SeqCst));
        }
        assert_eq!(counts, [1, 1]);
    }

    /// Whatever goes wrong elsewhere, a server that was confirmed with `https` gets no login without it.
    #[tokio::test]
    async fn a_client_for_https_asks_nothing_without_it() {
        let server = a_server().await;
        let address = Url::parse("https://reader.example/").unwrap();
        for reach in [Reach::Home, Reach::Public, Reach::ThisComputer] {
            let client = client_with_login(&address, reach, SystemNames).unwrap();
            let asked = client.build().unwrap().post(server.uri()).body("{}");
            assert!(asked.send().await.is_err(), "{reach:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Only a broken connection is a reason to ask for a feed again, and not a slow server.
    #[tokio::test]
    async fn a_silent_server_is_asked_once_for_a_feed() {
        let silent = MockServer::start().await;
        let never = ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600));
        Mock::given(any()).respond_with(never).mount(&silent).await;
        let line = Line::to(&silent).await;
        let fetcher = line.fetcher(Duration::from_secs(2), client);
        let answer = fetcher.get(text_at(&line.url)).await;
        assert_eq!(answer.err(), Some(FetchError::Timeout));
        assert_eq!(line.connections.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_time_limit_covers_all_redirects_together() {
        let server = MockServer::start().await;
        for hop in 0..4 {
            let next = ResponseTemplate::new(302)
                .insert_header("location", format!("/{}", hop + 1))
                .set_delay(Duration::from_millis(200));
            Mock::given(path(format!("/{hop}")))
                .respond_with(next)
                .mount(&server)
                .await;
        }
        let allowed = HashSet::from([("127.0.0.1".to_owned(), server.address().port())]);
        let fetcher = Fetcher {
            timeout: Duration::from_millis(500),
            ..Fetcher::new(allowed)
        };
        let url = Url::parse(&format!("{}/0", server.uri())).unwrap();
        let request = text_at(&url);
        assert_eq!(fetcher.get(request).await.err(), Some(FetchError::Timeout));
    }
}
