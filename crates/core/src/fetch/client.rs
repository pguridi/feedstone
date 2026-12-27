//! The HTTP client that enforces the fetch limits.

use std::collections::HashSet;
use std::error::Error;
use std::time::Duration;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use jiff::Timestamp;
use jiff::fmt::rfc2822::DateTimeParser;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{
    CONTENT_TYPE, ETAG, HeaderMap, HeaderName, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED,
    LOCATION, RETRY_AFTER,
};
use reqwest::{Client, ClientBuilder, redirect};
use url::{Host, Url};

use super::{FetchError, Request, Response, is_public};

const USER_AGENT: &str = "feedstone/0.1";
/// For the whole fetch: every redirect, and reading the body.
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
/// How much of a page is searched for its encoding.
const ENCODING_SEARCH_BYTES: usize = 1024;

/// Fetches links, refusing every address that is not public unless it was allowed.
pub struct Fetcher {
    allowed_private_hosts: HashSet<(String, u16)>,
    /// Connects only to public addresses.
    public: Client,
    /// Connects anywhere. Only for `allowed_private_hosts`.
    unrestricted: Client,
    timeout: Duration,
}

impl Fetcher {
    /// `allowed_private_hosts` holds the host, as `Url::host_str` writes it, and the port of each
    /// private server that the user confirmed. Any request or redirect may then reach it.
    ///
    /// # Panics
    ///
    /// If the system cannot set up TLS.
    pub fn new(allowed_private_hosts: HashSet<(String, u16)>) -> Fetcher {
        let build = |client: ClientBuilder| client.build().expect("TLS is available");
        Fetcher {
            allowed_private_hosts,
            public: build(client().dns_resolver(PublicOnly)),
            unrestricted: build(client()),
            timeout: TIMEOUT,
        }
    }

    pub async fn get(&self, req: Request) -> Result<Response, FetchError> {
        tokio::time::timeout(self.timeout, self.follow(req))
            .await
            .unwrap_or(Err(FetchError::Timeout))
    }

    async fn follow(&self, req: Request) -> Result<Response, FetchError> {
        let mut url = req.url;
        for _ in 0..=MAX_REDIRECTS {
            let mut request = self.client_for(&url)?.get(url.clone());
            if let Some(etag) = &req.etag {
                request = request.header(IF_NONE_MATCH, etag);
            }
            if let Some(last_modified) = &req.last_modified {
                request = request.header(IF_MODIFIED_SINCE, last_modified);
            }
            let response = request.send().await.map_err(fetch_error)?;
            let status = response.status().as_u16();
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                return read(url, response, req.max_bytes).await;
            }
            url = header(response.headers(), LOCATION)
                .and_then(|location| url.join(location).ok())
                .ok_or(FetchError::Status(status))?;
        }
        Err(FetchError::TooManyRedirects)
    }

    /// Picks the client for one request, or refuses the address. An IP address written in the link
    /// never reaches the DNS resolver, so it is checked here.
    fn client_for(&self, url: &Url) -> Result<&Client, FetchError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(FetchError::BadScheme);
        }
        if let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default())
            && self
                .allowed_private_hosts
                .contains(&(host.to_owned(), port))
        {
            return Ok(&self.unrestricted);
        }
        match url.host() {
            Some(Host::Domain(_)) => Ok(&self.public), // checked by PublicOnly
            Some(Host::Ipv4(ip)) if is_public(ip.into()) => Ok(&self.public),
            Some(Host::Ipv6(ip)) if is_public(ip.into()) => Ok(&self.public),
            _ => Err(FetchError::BlockedAddress),
        }
    }
}

/// The settings both clients share.
fn client() -> ClientBuilder {
    Client::builder()
        .user_agent(USER_AGENT)
        // Redirects are followed in `follow`, which checks each one.
        .redirect(redirect::Policy::none())
        // A proxy would connect for us and skip the address checks.
        .no_proxy()
}

/// Resolves names to public addresses only. The client connects to exactly what this returns, so
/// a second DNS answer cannot replace the checked one.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let (public, blocked): (Vec<_>, Vec<_>) = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .partition(|address| is_public(address.ip()));
            if public.is_empty() && !blocked.is_empty() {
                return Err(FetchError::BlockedAddress.into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

/// Turns a client error into ours, finding the refusal of `PublicOnly` inside it.
fn fetch_error(error: reqwest::Error) -> FetchError {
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

async fn read(
    final_url: Url,
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Response, FetchError> {
    let mut body = Vec::new();
    if response.status().is_success() {
        // Saves a download when the server admits the size. The count below is the real limit.
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(FetchError::TooLarge);
        }
        // Chunks arrive decompressed, so a small file that expands is stopped too.
        while let Some(chunk) = response.chunk().await.map_err(fetch_error)? {
            if chunk.len() > max_bytes - body.len() {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
    }
    let headers = response.headers();
    let owned = |name| header(headers, name).map(str::to_owned);
    Ok(Response {
        final_url,
        status: response.status().as_u16(),
        body: decode(&body, header(headers, CONTENT_TYPE)),
        etag: owned(ETAG),
        last_modified: owned(LAST_MODIFIED),
        retry_after: header(headers, RETRY_AFTER).and_then(wait),
    })
}

fn header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

/// Reads `Retry-After`: seconds, or a date.
fn wait(value: &str) -> Option<Duration> {
    if let Ok(seconds) = value.parse::<u32>() {
        return Some(Duration::from_secs(seconds.into()));
    }
    let until = DateTimeParser::new().parse_timestamp(value).ok()?;
    // A date in the past is negative, and means no wait.
    Some(
        until
            .duration_since(Timestamp::now())
            .try_into()
            .unwrap_or(Duration::ZERO),
    )
}

/// Turns bytes into text. A byte order mark wins, then the header, then the page's own
/// declaration. Without any, bytes that are not UTF-8 are taken as Windows-1252.
fn decode(body: &[u8], content_type: Option<&str>) -> String {
    let encoding = content_type
        .and_then(|value| declared(&value.to_ascii_lowercase(), "charset"))
        .or_else(|| declared_in_page(body))
        .unwrap_or_else(|| {
            if std::str::from_utf8(body).is_ok() {
                UTF_8
            } else {
                WINDOWS_1252
            }
        });
    encoding.decode(body).0.into_owned()
}

/// Looks for an XML declaration or a `meta` tag at the start of the raw bytes, without parsing.
fn declared_in_page(body: &[u8]) -> Option<&'static Encoding> {
    let start = &body[..body.len().min(ENCODING_SEARCH_BYTES)];
    let start = String::from_utf8_lossy(start).to_ascii_lowercase();
    let xml = start
        .trim_start()
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split("?>").next());
    xml.and_then(|xml| declared(xml, "encoding"))
        .or_else(|| {
            start
                .split("<meta")
                .skip(1)
                .find_map(|rest| declared(rest.split('>').next()?, "charset"))
        })
        // Text we could read as ASCII is not UTF-16, whatever it says.
        .map(Encoding::output_encoding)
}

/// Finds `key=encoding` in lower-case text.
fn declared(text: &str, key: &str) -> Option<&'static Encoding> {
    text.split(key).skip(1).find_map(|rest| {
        let value = rest.trim_start().strip_prefix('=')?.trim_start();
        let label = value.trim_start_matches(['"', '\'']);
        let end = label.find(|c: char| c.is_whitespace() || "\"';/".contains(c));
        let label = &label[..end.unwrap_or(label.len())];
        Encoding::for_label(label.as_bytes())
    })
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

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
        let request = Request {
            url,
            max_bytes: 10,
            etag: None,
            last_modified: None,
        };
        assert_eq!(fetcher.get(request).await.err(), Some(FetchError::Timeout));
    }
}
