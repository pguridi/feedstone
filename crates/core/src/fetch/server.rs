//! The fetcher for a sync server, and the only one that knows its login.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use reqwest::dns::Resolve;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, RequestBuilder, Response, retry};
use tokio::sync::Mutex;
use tokio::time::timeout;
use url::Url;

use super::address::{is_local, is_upgrade, written_ip};
use super::client::{
    Only, SystemNames, TIMEOUT, client, fetch_error, is_redirect, read, redirect_target,
};
use super::{FetchError, Request, decode, is_public, is_web};
use crate::sync::protocol::{
    self, BadAnswer, Kind, Needs, NoToken, Token, authorization, read_login, read_token,
};

/// The most bytes of all answers in 24 hours, after unpacking. After a start of the app it begins anew.
/// What unpacks to nothing is not counted, because the client does not tell: only the time ends it.
const MAX_DAY: u64 = 200_000_000;
/// Shorter than the pause between two syncs, so that each asks again where a name leads to, and none
/// waits for a connection that died in sleep.
const IDLE: Duration = Duration::from_secs(5);
/// The most bytes in which a failed login is searched for a refusal, which is one short line.
const MAX_WORDS: usize = 4_096;

/// The name and password for a sync server. It has no `Debug`, because it is a secret.
#[derive(Clone)]
pub struct Account {
    pub name: String,
    pub password: String,
}

/// Why a sync server gave no answer. Neither these nor their messages contain the password or a token.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ServerError {
    /// Not http or https, or with a login, a query or a fragment.
    #[error("not the address of a sync server")]
    BadAddress,
    /// `http` is only for a server at home that the user confirmed.
    #[error("only https is allowed on the internet")]
    NeedsHttps,
    /// The request would leave the address that the user confirmed.
    #[error("outside the confirmed address")]
    OutsideAddress,
    /// The name or password is wrong. This fetcher asks nothing any more.
    #[error("the login was refused")]
    Refused,
    /// A redirect, which is not followed. With the address when the same server is now at `https`. Any
    /// other is not told, because the server can write there what it was sent, in any disguise.
    #[error("the server moved")]
    Moved(Option<Url>),
    /// Any other status that is no success. 401 means that a token was not taken that had just been given.
    #[error("unusable response with status {status}")]
    Status {
        status: u16,
        /// The server chooses it, so it can be very long.
        retry_after: Option<Duration>,
    },
    /// The answer to the login has no token, or is none of a kind that we know.
    #[error("not an answer of a sync server")]
    Unreadable,
    /// Another program answers at this address now, so the IDs of the one before mean nothing. It got the
    /// login and no request.
    #[error("another kind of server")]
    OtherKind(Kind),
    /// A change without its token is not sent.
    #[error(transparent)]
    NoToken(#[from] NoToken),
    /// The answers of the last 24 hours were too large.
    #[error("the limit of the day is reached")]
    DayLimit,
    #[error(transparent)]
    Fetch(#[from] FetchError),
}

impl From<BadAnswer> for ServerError {
    fn from(_: BadAnswer) -> ServerError {
        ServerError::Unreadable
    }
}

/// Asks one sync server, and only below the address that the user confirmed. It follows no redirect. It
/// has no `Debug`, because it holds the login.
pub struct ServerFetcher {
    address: Url,
    account: Account,
    client: Client,
    timeout: Duration,
    max_day: u64,
    /// Locked for a whole question, so that there is one at a time.
    state: Mutex<State>,
}

struct State {
    /// `None` before the first login, if nobody said it.
    kind: Option<Kind>,
    tokens: Option<Arc<Tokens>>,
    attempt: Attempt,
    /// When the 24 hours began that `read` counts.
    since: Timestamp,
    /// The bytes of all answers in that time.
    read: Arc<AtomicU64>,
}

/// The one login that a sync may try.
enum Attempt {
    Left,
    Used,
    Failed(ServerError),
}

/// What a login gives. Without one it is empty.
#[derive(Default)]
struct Tokens {
    /// The whole header `Authorization`.
    header: Option<String>,
    /// What a change needs besides.
    token: Option<Token>,
}

impl ServerFetcher {
    /// `is_home` says that the user confirmed this address as one at home. Only then it may be `http`,
    /// which reaches private addresses only, or an `https` server with a private address.
    ///
    /// # Panics
    ///
    /// If the system cannot set up TLS.
    pub fn new(
        address: Url,
        is_home: bool,
        account: Account,
    ) -> Result<ServerFetcher, ServerError> {
        ServerFetcher::with_names(address, is_home, account, SystemNames)
    }

    fn with_names(
        address: Url,
        is_home: bool,
        account: Account,
        names: impl Resolve + 'static,
    ) -> Result<ServerFetcher, ServerError> {
        let has_login = !address.username().is_empty() || address.password().is_some();
        let has_more = address.query().is_some() || address.fragment().is_some();
        if !is_web(&address) || has_login || has_more {
            return Err(ServerError::BadAddress);
        }
        let is_encrypted = address.scheme() == "https";
        let is_allowed: Option<fn(IpAddr) -> bool> = match (is_encrypted, is_home) {
            (false, false) => return Err(ServerError::NeedsHttps),
            (false, true) => Some(is_local),
            // Its certificate proves who it is, wherever it answers from.
            (true, true) => None,
            (true, false) => Some(is_public),
        };
        let mut client = client()
            .retry(retry::never())
            .pool_idle_timeout(IDLE)
            .https_only(is_encrypted);
        if let Some(is_allowed) = is_allowed {
            let host = address.host().ok_or(ServerError::BadAddress)?;
            if written_ip(&host).is_some_and(|ip| !is_allowed(ip)) {
                return Err(FetchError::BlockedAddress.into());
            }
            client = client.dns_resolver(Only { is_allowed, names });
        }
        Ok(ServerFetcher {
            client: client.build().expect("TLS is available"),
            address,
            account,
            timeout: TIMEOUT,
            max_day: MAX_DAY,
            state: Mutex::new(State {
                kind: None,
                tokens: None,
                attempt: Attempt::Left,
                since: Timestamp::now(),
                read: Arc::default(),
            }),
        })
    }

    /// Asks only a server of this kind. Without it, of the kind that the first login shows.
    pub fn of_kind(mut self, kind: Kind) -> ServerFetcher {
        self.state.get_mut().kind = Some(kind);
        self
    }

    /// Logs in, if there was no login yet, and says which server it is. `ask` then uses this login.
    pub async fn log_in(&self) -> Result<Kind, ServerError> {
        let mut state = self.state.lock().await;
        self.tokens(&mut state).await?;
        // Each login that gives tokens notes it.
        state.kind.ok_or(ServerError::Unreadable)
    }

    /// Allows one more login, unless one was refused. A new fetcher has one already. Who forgets this call
    /// gets no other, so that a mistake cannot lock the account. Two syncs at once would have one each.
    pub async fn start_sync(&self) {
        let attempt = &mut self.state.lock().await.attempt;
        if !matches!(attempt, Attempt::Failed(ServerError::Refused)) {
            *attempt = Attempt::Left;
        }
    }

    /// Asks, after a login if there is no token yet, or if the server does not take it any more. Gives
    /// the body, and only of a success.
    pub async fn ask(&self, request: &protocol::Request) -> Result<String, ServerError> {
        // Before a login that would be for nothing.
        self.below(request.path)?;
        let mut state = self.state.lock().await;
        let tokens = self.tokens(&mut state).await?;
        let answer = self.send(request, &tokens, &mut state).await;
        let is_old = matches!(answer, Err(ServerError::Status { status: 401, .. }));
        if !is_old || !matches!(state.attempt, Attempt::Left) {
            return answer;
        }
        let tokens = self.try_login(&mut state).await?;
        self.send(request, &tokens, &mut state).await
    }

    /// Those of the last login, or of a new one.
    async fn tokens(&self, state: &mut State) -> Result<Arc<Tokens>, ServerError> {
        match &state.tokens {
            Some(tokens) => Ok(tokens.clone()),
            None => self.try_login(state).await,
        }
    }

    /// Uses the one try of this sync, or says how it went.
    async fn try_login(&self, state: &mut State) -> Result<Arc<Tokens>, ServerError> {
        if let Attempt::Failed(error) = &state.attempt {
            return Err(error.clone());
        }
        // Counts also when nobody waits for the end, because the server may have got it.
        state.attempt = Attempt::Failed(FetchError::Timeout.into());
        state.tokens = None;
        match self.get_tokens(state).await {
            Ok(tokens) => {
                let tokens = Arc::new(tokens);
                state.attempt = Attempt::Used;
                state.tokens = Some(tokens.clone());
                Ok(tokens)
            }
            Err(error) => {
                state.attempt = Attempt::Failed(error.clone());
                Err(error)
            }
        }
    }

    async fn get_tokens(&self, state: &mut State) -> Result<Tokens, ServerError> {
        let mut tokens = Tokens::default();
        let login = protocol::login(&self.account.name, &self.account.password);
        let answer = self.send(&login, &tokens, state).await?;
        let (login, kind) = read_login(&answer)?;
        if *state.kind.get_or_insert(kind) != kind {
            return Err(ServerError::OtherKind(kind));
        }
        tokens.header = Some(authorization(&login));

        let answer = self.send(&protocol::token(), &tokens, state).await?;
        tokens.token = Some(read_token(&answer)?);
        Ok(tokens)
    }

    fn request(
        &self,
        request: &protocol::Request,
        tokens: &Tokens,
    ) -> Result<RequestBuilder, ServerError> {
        let mut url = self.below(request.path)?;
        url.set_query(request.query().as_deref());
        let mut built = match request.body(tokens.token.as_ref())? {
            Some(form) => self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(form),
            None => self.client.get(url),
        };
        if let Some(header) = &tokens.header {
            let header = HeaderValue::from_bytes(header.as_bytes());
            let mut header = header.map_err(|_| ServerError::Unreadable)?;
            // Then no log of a library shows it.
            header.set_sensitive(true);
            built = built.header(AUTHORIZATION, header);
        }
        Ok(built)
    }

    /// Every request goes through here.
    async fn send(
        &self,
        request: &protocol::Request,
        tokens: &Tokens,
        state: &mut State,
    ) -> Result<String, ServerError> {
        let built = self.request(request, tokens)?;
        let room = state.room(self.max_day);
        if room == 0 {
            return Err(ServerError::DayLimit);
        }
        let limits = Request {
            url: self.address.clone(),
            max_bytes: request.max_bytes.min(room),
            etag: None,
            last_modified: None,
            read: Some(state.read.clone()),
        };
        let answer = async {
            let mut response = built.send().await.map_err(fetch_error)?;
            if is_redirect(response.status().as_u16()) {
                let place = self.new_place(request.path, &response);
                return Err(ServerError::Moved(place));
            }
            let status = response.status();
            let is_login = request.needs == Needs::Nothing;
            if is_login && matches!(status.as_u16(), 401 | 403) {
                return Err(ServerError::Refused);
            }
            // `read` skips the body of a failure, but it can say that the login was refused. It gets a
            // tenth of the time, so that a slow one does not cost the status.
            let words = match is_login && !status.is_success() {
                true => start_of_body(&mut response, self.timeout / 10, &state.read).await,
                false => Vec::new(),
            };
            let answer = read(self.address.clone(), response, &limits, false).await?;
            if is_login && (refuses(&words) || refuses(&answer.body)) {
                return Err(ServerError::Refused);
            }
            if !status.is_success() {
                return Err(ServerError::Status {
                    status: answer.status,
                    retry_after: answer.retry_after,
                });
            }
            Ok(decode(&answer.body, answer.content_type.as_deref()))
        };
        let answer = timeout(self.timeout, answer).await;
        match answer.unwrap_or(Err(FetchError::Timeout.into())) {
            Err(ServerError::Fetch(FetchError::TooLarge)) if room < request.max_bytes => {
                Err(ServerError::DayLimit)
            }
            answer => answer,
        }
    }

    /// The address of a request. Only plain names pass, so nothing in a path can lead out of the address:
    /// no dots, no signs that a server might decode, and no empty part.
    fn below(&self, path: &str) -> Result<Url, ServerError> {
        let is_name = |part: &str| !part.is_empty() && part.bytes().all(is_plain);
        let names = path.strip_prefix('/');
        if !names.is_some_and(|names| names.split('/').all(is_name)) {
            return Err(ServerError::OutsideAddress);
        }
        let base = self.address.path();
        let base = base.strip_suffix('/').unwrap_or(base);
        let mut url = self.address.clone();
        url.set_path(&format!("{base}{path}"));
        Ok(url)
    }

    /// Where the same server is now at `https`, if a redirect says so. Nothing in it is chosen by the
    /// server, so it cannot hold a secret.
    fn new_place(&self, path: &str, response: &Response) -> Option<Url> {
        let place = redirect_target(response.url(), response)?;
        let has_moved = is_upgrade(&self.below(path).ok()?, &place);
        let mut new = self.address.clone();
        new.set_scheme("https").ok()?;
        new.set_port(place.port()).ok()?;
        has_moved.then_some(new)
    }
}

impl State {
    /// How many bytes the server may still send. The 24 hours also begin anew when the clock was set
    /// back.
    fn room(&mut self, max_day: u64) -> usize {
        let now = Timestamp::now();
        let end = self.since + SignedDuration::from_hours(24);
        if !(self.since..end).contains(&now) {
            self.since = now;
            self.read.store(0, Ordering::Relaxed);
        }
        let room = max_day.saturating_sub(self.read.load(Ordering::Relaxed));
        usize::try_from(room).unwrap_or(usize::MAX)
    }
}

/// A character that means nothing in an address, however it is written.
fn is_plain(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')
}

/// What arrives of a body in this time, up to [`MAX_WORDS`]. An error only ends it.
async fn start_of_body(response: &mut Response, time: Duration, read: &AtomicU64) -> Vec<u8> {
    let mut start = Vec::new();
    let fill = async {
        while start.len() < MAX_WORDS
            && let Ok(Some(chunk)) = response.chunk().await
        {
            read.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            let room = MAX_WORDS - start.len();
            start.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
    };
    let _ = timeout(time, fill).await;
    start
}

/// Whether an answer to a login says that the name or password is wrong. FreshRSS and Miniflux say it with
/// the status, others with this line.
fn refuses(body: &[u8]) -> bool {
    let mut lines = body.split(|byte| *byte == b'\n').map(<[u8]>::trim_ascii);
    lines.any(|line| line == b"Error=BadAuthentication")
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicUsize;

    use reqwest::dns::{Addrs, Name, Resolving};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use wiremock::matchers::{any, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::sync::protocol::{ItemId, Mark, set_mark};

    const BODY: usize = 1_000;

    fn account() -> Account {
        Account {
            name: "alice".to_owned(),
            password: "secret".to_owned(),
        }
    }

    fn ids() -> protocol::Request {
        let mut request = protocol::feeds();
        request.path = "/ids";
        request
    }

    async fn route(server: &MockServer, at: &str, answer: ResponseTemplate) {
        let mock = Mock::given(path(at)).respond_with(answer);
        mock.mount(server).await;
    }

    /// Ends each connection, so that the next request looks up the name again.
    async fn a_reader() -> MockServer {
        let server = MockServer::start().await;
        for (at, body) in [
            ("/accounts/ClientLogin", "LSID=null\nAuth=a".to_owned()),
            ("/reader/api/0/token", "t".to_owned()),
            ("/ids", "a".repeat(BODY)),
        ] {
            let answer = ResponseTemplate::new(200).set_body_string(body);
            let answer = answer.insert_header("connection", "close");
            route(&server, at, answer).await;
        }
        server
    }

    /// Leads each name to the next of these addresses, and then always to the last.
    struct InTurn(Vec<Vec<&'static str>>, AtomicUsize);

    impl Resolve for InTurn {
        fn resolve(&self, _: Name) -> Resolving {
            let turn = self.1.fetch_add(1, Ordering::SeqCst);
            let found = self.0[turn.min(self.0.len() - 1)].iter();
            let found = found.map(|ip| SocketAddr::new(ip.parse().unwrap(), 0));
            let found: Vec<_> = found.collect();
            Box::pin(async move { Ok(Box::new(found.into_iter()) as Addrs) })
        }
    }

    /// The addresses are of a range that belongs to nobody.
    #[tokio::test]
    async fn a_home_name_that_becomes_public_gets_nothing() {
        let blocked = Err(ServerError::Fetch(FetchError::BlockedAddress));
        for (is_public_from, requests) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
            let server = a_reader().await;
            let mut turns = vec![vec!["127.0.0.1"]; is_public_from];
            turns.push(vec!["203.0.113.7", "2001:db8::7"]);
            let address = format!("http://nas.local:{}/", server.address().port());
            let names = InTurn(turns, AtomicUsize::new(0));
            let address = address.parse().unwrap();
            let fetcher = ServerFetcher::with_names(address, true, account(), names).unwrap();
            // The login, the token and the question each look the name up.
            let first = fetcher.ask(&ids()).await;
            assert_eq!(first.is_ok(), is_public_from == 3);
            assert_eq!(fetcher.ask(&ids()).await, blocked);
            let received = server.received_requests().await.unwrap();
            assert_eq!(received.len(), requests);
        }
    }

    #[tokio::test]
    async fn a_name_with_several_addresses_leads_only_to_those_at_home() {
        let server = a_reader().await;
        let address = format!("http://nas.local:{}/", server.address().port());
        let names = InTurn(vec![vec!["203.0.113.7", "127.0.0.1"]], AtomicUsize::new(0));
        let address = address.parse().unwrap();
        let fetcher = ServerFetcher::with_names(address, true, account(), names).unwrap();
        assert!(fetcher.ask(&ids()).await.is_ok());
    }

    #[tokio::test]
    async fn after_the_limit_of_a_day_nothing_is_asked_until_the_next() {
        let server = a_reader().await;
        let address: Url = server.uri().parse().unwrap();
        // With the login, which has 17 bytes, two answers fit and half a third.
        let fetcher = ServerFetcher {
            max_day: 17 + BODY as u64 * 5 / 2,
            ..ServerFetcher::new(address, true, account()).unwrap()
        };
        for _ in 0..2 {
            assert_eq!(fetcher.ask(&ids()).await.map(|body| body.len()), Ok(BODY));
        }
        assert_eq!(fetcher.ask(&ids()).await, Err(ServerError::DayLimit));

        fetcher
            .state
            .lock()
            .await
            .read
            .fetch_add(BODY as u64, Ordering::Relaxed);
        let before = server.received_requests().await.unwrap().len();
        assert_eq!(fetcher.ask(&ids()).await, Err(ServerError::DayLimit));
        let after = server.received_requests().await.unwrap().len();
        assert_eq!(before, after);

        for hours in [-25, 1] {
            let mut state = fetcher.state.lock().await;
            state.read.store(u64::MAX, Ordering::Relaxed);
            state.since = Timestamp::now() + SignedDuration::from_hours(hours);
            drop(state);
            assert!(fetcher.ask(&ids()).await.is_ok(), "{hours}");
        }
    }

    /// Keeps all that the libraries log, at the most detailed level. The server of the tests does not count:
    /// it logs what it was sent.
    struct Log(std::sync::Mutex<String>);

    static LOG: Log = Log(std::sync::Mutex::new(String::new()));

    impl log::Log for Log {
        fn enabled(&self, about: &log::Metadata) -> bool {
            !about.target().starts_with("wiremock")
        }

        fn log(&self, record: &log::Record) {
            if self.enabled(record.metadata()) {
                let line = format!("{} {}\n", record.target(), record.args());
                self.0.lock().unwrap().push_str(&line.to_lowercase());
            }
        }

        fn flush(&self) {}
    }

    /// The server sends all that it was sent back, in each place of an answer.
    #[tokio::test]
    async fn no_error_or_log_has_the_login() {
        const PATHS: [&str; 3] = ["/accounts/ClientLogin", "/reader/api/0/token", "/ids"];
        log::set_logger(&LOG).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        let secrets = ["hunter2", "tok3n-of-auth", "tok3n-of-form"];
        let echo = secrets.join("/");
        let mut errors = Vec::new();
        for status in [200, 302, 307, 400, 401, 403, 404, 429, 500, 503] {
            for at in PATHS {
                // Its library logs the most.
                for is_http2 in [false, true] {
                    let server = MockServer::start().await;
                    let answer = ResponseTemplate::new(status)
                        .insert_header("location", format!("https://evil.example/{echo}{at}"))
                        .insert_header("retry-after", &*echo)
                        .insert_header("content-type", &*echo)
                        .set_body_string(format!("{echo} {echo}"));
                    let login = ResponseTemplate::new(200);
                    let login = login.set_body_string("LSID=null\nAuth=alice/tok3n-of-auth");
                    let token = ResponseTemplate::new(200);
                    let token = token.set_body_string("alice/tok3n-of-form");
                    for (at, answer) in [(at, answer), (PATHS[0], login), (PATHS[1], token)] {
                        route(&server, at, answer).await;
                    }
                    let account = Account {
                        name: "alice".to_owned(),
                        password: "hunter2".to_owned(),
                    };
                    let address = server.uri().parse().unwrap();
                    let mut fetcher = ServerFetcher::new(address, true, account).unwrap();
                    if is_http2 {
                        fetcher.client = client().http2_prior_knowledge().build().unwrap();
                    }
                    let (_, mut request) = set_mark(&[ItemId(1)], Mark::Read, true).next().unwrap();
                    request.path = "/ids";
                    errors.extend(fetcher.ask(&request).await.err());
                }
            }
        }
        // All but the answers that are no error.
        assert_eq!(errors.len(), 58);
        for error in errors {
            let printed = format!("{error} {error:?} {error:#?}").to_lowercase();
            for secret in secrets {
                assert!(!printed.contains(secret), "{printed}");
            }
        }
        log::set_max_level(log::LevelFilter::Off);
        // The client of HTTP/2 was heard, and what it sent.
        let log = LOG.0.lock().unwrap().clone();
        for heard in ["starting new connection", "h2::client", "frame=headers"] {
            assert!(log.contains(heard), "{heard}");
        }
        for secret in secrets {
            let line = log.lines().find(|line| line.contains(secret));
            assert_eq!(line, None);
        }
    }

    /// No library logs a header today, but one that prints a request would.
    #[test]
    fn a_request_that_is_printed_shows_no_login() {
        let address = "https://reader.example/".parse().unwrap();
        let fetcher = ServerFetcher::new(address, false, account()).unwrap();
        let tokens = Tokens {
            header: Some("GoogleLogin auth=alice/tok3n".to_owned()),
            token: None,
        };
        let request = fetcher.request(&ids(), &tokens).unwrap();
        let printed = format!("{request:?}");
        assert!(printed.contains("authorization"), "{printed}");
        assert!(!printed.contains("tok3n"), "{printed}");
    }

    /// FreshRSS would take it.
    #[tokio::test]
    async fn a_change_without_a_token_is_not_sent() {
        let server = a_reader().await;
        let fetcher = ServerFetcher::new(server.uri().parse().unwrap(), true, account()).unwrap();
        let tokens = Tokens {
            header: Some("GoogleLogin auth=alice/tok3n".to_owned()),
            token: None,
        };
        let (_, edit) = set_mark(&[ItemId(1)], Mark::Read, true).next().unwrap();
        let mut state = fetcher.state.lock().await;
        let answer = fetcher.send(&edit, &tokens, &mut state).await;
        assert_eq!(answer, Err(ServerError::NoToken(NoToken)));
        let printed = format!("{answer:?} {}", answer.clone().unwrap_err());
        assert!(!printed.contains("tok3n"), "{printed}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Those of the system would stand in the same list as those of the variables. No test can set them.
    #[test]
    fn no_client_has_a_proxy() {
        let proxies = |client: &Client| format!("{client:?}").contains("proxies");
        assert!(proxies(&Client::new()));
        for (address, is_home) in [
            ("http://nas.local/", true),
            ("https://nas.local/", true),
            ("https://reader.example/", false),
        ] {
            let address = address.parse().unwrap();
            let fetcher = ServerFetcher::new(address, is_home, account()).unwrap();
            assert!(!proxies(&fetcher.client));
        }
    }

    /// A server that sends this start and then some bytes again and again, with a pause in milliseconds.
    async fn endless(start: &'static str, pause: u64, bytes: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await;
            let mut is_open = stream.write_all(start.as_bytes()).await.is_ok();
            while is_open {
                tokio::time::sleep(Duration::from_millis(pause)).await;
                is_open = stream.write_all(&vec![b'a'; bytes]).await.is_ok();
            }
        });
        address
    }

    /// Its words get little time and few bytes, so that the time to wait is not lost. A refusal among
    /// them counts, or the same password would be tried in every sync.
    #[tokio::test]
    async fn a_failed_login_with_an_endless_body_says_why() {
        let busy = "HTTP/1.1 503 Busy\r\nretry-after: 120\r\n\r\n";
        let refused = "HTTP/1.1 503 Busy\r\n\r\nError=BadAuthentication\n";
        let failed = ServerError::Status {
            status: 503,
            retry_after: Some(Duration::from_secs(120)),
        };
        for (start, error) in [(busy, failed), (refused, ServerError::Refused)] {
            for (pause, bytes) in [(20, 1), (0, 10_000)] {
                let address = endless(start, pause, bytes).await;
                let fetcher = ServerFetcher {
                    timeout: Duration::from_secs(5),
                    ..ServerFetcher::new(address.parse().unwrap(), true, account()).unwrap()
                };
                let answer = fetcher.ask(&ids()).await;
                assert_eq!(answer, Err(error.clone()), "{bytes}");
                let read = fetcher.state.lock().await.read.load(Ordering::Relaxed);
                assert!((1..100_000).contains(&read), "{read}");
            }
        }
    }

    /// One that never answers, and one that sends a little now and then.
    #[tokio::test]
    async fn an_endless_answer_ends_with_the_time() {
        let silent = MockServer::start().await;
        let never = ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600));
        Mock::given(any()).respond_with(never).mount(&silent).await;

        let drip = endless("HTTP/1.1 200 OK\r\n\r\n", 20, 1).await;
        for address in [silent.uri(), drip] {
            let fetcher = ServerFetcher {
                timeout: Duration::from_millis(500),
                ..ServerFetcher::new(address.parse().unwrap(), true, account()).unwrap()
            };
            let timeout = ServerError::Fetch(FetchError::Timeout);
            assert_eq!(fetcher.ask(&ids()).await, Err(timeout), "{address}");
        }
    }
}
