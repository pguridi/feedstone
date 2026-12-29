//! The fetcher for a sync server, and the only one that knows its login.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use reqwest::dns::Resolve;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Response, retry};
use tokio::sync::Mutex;
use tokio::time::timeout;
use url::Url;

use super::address::{is_local, written_ip};
use super::client::{
    Only, SystemNames, TIMEOUT, client, fetch_error, is_redirect, read, redirect_target,
};
use super::{FetchError, Request, decode, is_public, is_web};
use crate::sync::protocol::{self, BadAnswer, Token, authorization, read_login, read_token};

/// The most bytes of all answers in 24 hours, after unpacking. After a start of the app it begins anew.
const MAX_DAY: u64 = 200_000_000;
/// Shorter than the pause between two syncs, so that each asks again where a name leads to, and none
/// waits for a connection that died in sleep.
const IDLE: Duration = Duration::from_secs(5);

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
    /// A redirect, which is not followed. With the new address of the server, or only its site when the
    /// rest is not known. The server chose it, so the user must confirm it like any other.
    #[error("the server moved")]
    Moved(Option<Url>),
    /// Any other status that is no success. 401 means that a token was not taken that had just been given.
    #[error("unusable response with status {status}")]
    Status {
        status: u16,
        /// The server chooses it, so it can be very long.
        retry_after: Option<Duration>,
    },
    /// The answer to the login has no token.
    #[error("not an answer of a sync server")]
    Unreadable,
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
    /// The secret part of both as text, to find it where a server repeats it.
    secrets: Vec<String>,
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
                tokens: None,
                attempt: Attempt::Left,
                since: Timestamp::now(),
                read: Arc::default(),
            }),
        })
    }

    /// Allows one more login, unless the last one was refused. Without this call there is none, so that
    /// a mistake cannot lock the account.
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
        let tokens = match &state.tokens {
            Some(tokens) => tokens.clone(),
            None => self.log_in(&mut state).await?,
        };
        let answer = self.send(request, &tokens, &mut state).await;
        let is_old = matches!(answer, Err(ServerError::Status { status: 401, .. }));
        if !is_old || !matches!(state.attempt, Attempt::Left) {
            return answer;
        }
        let tokens = self.log_in(&mut state).await?;
        self.send(request, &tokens, &mut state).await
    }

    /// Uses the one try of this sync, or says how it went.
    async fn log_in(&self, state: &mut State) -> Result<Arc<Tokens>, ServerError> {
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
        let answer = self.send(&login, &tokens, state).await;
        let answer = answer.map_err(|error| match error {
            ServerError::Status {
                status: 401 | 403, ..
            } => ServerError::Refused,
            other => other,
        })?;
        let header = authorization(&read_login(&answer)?);
        tokens.secrets.push(secret_part(&header));
        tokens.header = Some(header);

        let answer = self.send(&protocol::token(), &tokens, state).await?;
        tokens.token = Some(read_token(&answer)?);
        tokens.secrets.push(secret_part(&answer));
        Ok(tokens)
    }

    /// Every request goes through here.
    async fn send(
        &self,
        request: &protocol::Request,
        tokens: &Tokens,
        state: &mut State,
    ) -> Result<String, ServerError> {
        let mut url = self.below(request.path)?;
        url.set_query(request.query().as_deref());
        let mut built = match request.body(tokens.token.as_ref()) {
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
            let response = built.send().await.map_err(fetch_error)?;
            if is_redirect(response.status().as_u16()) {
                let place = self.new_place(request.path, &response, &tokens.secrets);
                return Err(ServerError::Moved(place));
            }
            let answer = read(self.address.clone(), response, &limits, false).await?;
            if !(200..300).contains(&answer.status) {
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

    /// Where a redirect says that the server is now. `None` if that is nothing new, or if it might
    /// contain a secret: a server can write there what it was sent.
    fn new_place(&self, path: &str, response: &Response, secrets: &[String]) -> Option<Url> {
        let mut place = redirect_target(response.url(), response)?;
        if !is_web(&place) {
            return None;
        }
        let base = place.path().strip_suffix(path).unwrap_or_default();
        let base = format!("{base}/");
        place.set_path(&base);
        place.set_query(None);
        place.set_fragment(None);
        place.set_username("").ok()?;
        place.set_password(None).ok()?;

        // Other signs can be written in several ways, so they are left out and not compared.
        let is_fit = |c: u8| is_plain(c) || matches!(c, b'/' | b'.');
        let text = place.as_str().to_lowercase();
        let mut secrets = secrets.iter().chain([&self.account.password]);
        let is_secret = secrets.any(|secret| text.contains(&secret.to_lowercase()));
        let whole = |url: &Url| url.as_str().trim_end_matches('/').to_owned();
        let is_new = whole(&place) != whole(&self.address);
        (base.bytes().all(is_fit) && !is_secret && is_new).then_some(place)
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

/// The end of a token, which begins with the name of the user: `alice/1234`.
fn secret_part(token: &str) -> String {
    let token = token.trim();
    let end = token.rsplit(['/', '=']).next();
    end.unwrap_or(token).to_owned()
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

    /// Ends each connection, so that the next request looks up the name again.
    async fn a_reader() -> MockServer {
        let server = MockServer::start().await;
        for (at, body) in [
            ("/accounts/ClientLogin", "Auth=a".to_owned()),
            ("/reader/api/0/token", "t".to_owned()),
            ("/ids", "a".repeat(BODY)),
        ] {
            let answer = ResponseTemplate::new(200).set_body_string(body);
            let answer = answer.insert_header("connection", "close");
            Mock::given(path(at))
                .respond_with(answer)
                .mount(&server)
                .await;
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
        // With the login, which has 7 bytes, two answers fit and half a third.
        let fetcher = ServerFetcher {
            max_day: 7 + BODY as u64 * 5 / 2,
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

    /// One that never answers, and one that sends a little now and then.
    #[tokio::test]
    async fn an_endless_answer_ends_with_the_time() {
        let silent = MockServer::start().await;
        let never = ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600));
        Mock::given(any()).respond_with(never).mount(&silent).await;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let drip = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await;
            let start = b"HTTP/1.1 200 OK\r\n\r\n";
            let mut is_open = stream.write_all(start).await.is_ok();
            while is_open {
                tokio::time::sleep(Duration::from_millis(20)).await;
                is_open = stream.write_all(b"a").await.is_ok();
            }
        });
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
