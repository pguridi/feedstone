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
use url::form_urlencoded::Serializer;

use super::address::{is_local, written_ip};
use super::client::{
    Only, SystemNames, TIMEOUT, client, fetch_error, is_redirect, read, redirect_target,
};
use super::{FetchError, Request, decode, is_public, is_web};

const LOGIN: &str = "/accounts/ClientLogin";
const TOKEN: &str = "/reader/api/0/token";
/// The most bytes of an answer to a login, and of any other whatever its request allows. All limits count
/// after unpacking.
const MAX_LOGIN: usize = 16 * 1024;
const MAX_ANSWER: usize = 30_000_000;
/// The most bytes of all answers in 24 hours. After a start of the app it begins anew.
const MAX_DAY: u64 = 200_000_000;
/// The longest token. Those of FreshRSS and Miniflux have less than 100 characters.
const MAX_TOKEN: usize = 1_000;
/// Shorter than the pause between two syncs, so that each asks again where a name leads to, and none
/// waits for a connection that died in sleep.
const IDLE: Duration = Duration::from_secs(5);

/// The name and password for a sync server. It has no `Debug`, because it is a secret.
#[derive(Clone)]
pub struct Login {
    pub name: String,
    pub password: String,
}

/// A question to a sync server, without its address and login. It has no `Debug`, because it says what
/// the user reads.
#[derive(Clone)]
pub struct ServerRequest {
    path: &'static str,
    values: Vec<(&'static str, String)>,
    is_post: bool,
    max_bytes: usize,
}

impl ServerRequest {
    /// `path` is what follows the address of the server, such as `/reader/api/0/tag/list`. It is fixed in
    /// the code: what comes from outside, such as an ID, is a value. `max_bytes` counts after unpacking.
    pub fn get(
        path: &'static str,
        values: Vec<(&'static str, String)>,
        max_bytes: usize,
    ) -> ServerRequest {
        ServerRequest {
            path,
            values,
            is_post: false,
            max_bytes: max_bytes.min(MAX_ANSWER),
        }
    }

    /// The values go into a form, together with the token `T`, which the fetcher adds.
    pub fn post(
        path: &'static str,
        values: Vec<(&'static str, String)>,
        max_bytes: usize,
    ) -> ServerRequest {
        ServerRequest {
            is_post: true,
            ..ServerRequest::get(path, values, max_bytes)
        }
    }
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

/// Asks one sync server, and only below the address that the user confirmed. It follows no redirect. It
/// has no `Debug`, because it holds the login.
pub struct ServerFetcher {
    address: Url,
    login: Login,
    client: Client,
    timeout: Duration,
    max_day: u64,
    /// Locked for a whole question, so that there is one at a time.
    state: Mutex<State>,
}

struct State {
    tokens: Option<Tokens>,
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

#[derive(Clone)]
struct Tokens {
    /// For the header of each request.
    auth: String,
    /// For the value `T` of each form.
    form: String,
}

impl ServerFetcher {
    /// `is_home` says that the user confirmed this address as one at home. Only then it may be `http`,
    /// which reaches private addresses only, or an `https` server with a private address.
    ///
    /// # Panics
    ///
    /// If the system cannot set up TLS.
    pub fn new(address: Url, is_home: bool, login: Login) -> Result<ServerFetcher, ServerError> {
        ServerFetcher::with_names(address, is_home, login, SystemNames)
    }

    fn with_names(
        address: Url,
        is_home: bool,
        login: Login,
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
            login,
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
    pub async fn ask(&self, request: ServerRequest) -> Result<String, ServerError> {
        let url = self.below(request.path)?;
        let mut state = self.state.lock().await;
        let tokens = match &state.tokens {
            Some(tokens) => tokens.clone(),
            None => self.log_in(&mut state).await?,
        };
        let answer = self.ask_with(&tokens, &request, &url, &mut state).await;
        let is_old = matches!(answer, Err(ServerError::Status { status: 401, .. }));
        if !is_old || !matches!(state.attempt, Attempt::Left) {
            return answer;
        }
        let tokens = self.log_in(&mut state).await?;
        self.ask_with(&tokens, &request, &url, &mut state).await
    }

    async fn ask_with(
        &self,
        tokens: &Tokens,
        request: &ServerRequest,
        url: &Url,
        state: &mut State,
    ) -> Result<String, ServerError> {
        let values = request.values.iter();
        let values = values.map(|(name, value)| (*name, value.as_str()));
        let built = if request.is_post {
            let values = values.chain([("T", tokens.form.as_str())]);
            with_form(self.client.post(url.clone()), values)
        } else {
            let mut url = url.clone();
            if !request.values.is_empty() {
                url.query_pairs_mut().extend_pairs(values);
            }
            self.client.get(url)
        };
        let built = signed(built, &tokens.auth);
        let secrets = [&*tokens.auth, &*tokens.form];
        self.send(built, request.path, request.max_bytes, &secrets, state)
            .await
    }

    /// Uses the one try of this sync, or says how it went.
    async fn log_in(&self, state: &mut State) -> Result<Tokens, ServerError> {
        if let Attempt::Failed(error) = &state.attempt {
            return Err(error.clone());
        }
        // Counts also when nobody waits for the end, because the server may have got it.
        state.attempt = Attempt::Failed(FetchError::Timeout.into());
        state.tokens = None;
        match self.get_tokens(state).await {
            Ok(tokens) => {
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
        let values = [
            ("Email", self.login.name.as_str()),
            ("Passwd", self.login.password.as_str()),
        ];
        let login = with_form(self.client.post(self.below(LOGIN)?), values);
        let answer = self.send(login, LOGIN, MAX_LOGIN, &[], state).await;
        let answer = answer.map_err(|error| match error {
            ServerError::Status {
                status: 401 | 403, ..
            } => ServerError::Refused,
            other => other,
        })?;
        let auth = answer.lines().find_map(|line| line.strip_prefix("Auth="));
        let auth = auth.and_then(token).ok_or(ServerError::Unreadable)?;

        let ask = signed(self.client.get(self.below(TOKEN)?), &auth);
        let form = self.send(ask, TOKEN, MAX_LOGIN, &[&auth], state).await?;
        let form = token(&form).ok_or(ServerError::Unreadable)?;
        Ok(Tokens { auth, form })
    }

    /// Every request goes through here. `secrets` are those that the server was sent besides the password.
    async fn send(
        &self,
        request: RequestBuilder,
        path: &str,
        max_bytes: usize,
        secrets: &[&str],
        state: &mut State,
    ) -> Result<String, ServerError> {
        let room = state.room(self.max_day);
        if room == 0 {
            return Err(ServerError::DayLimit);
        }
        let limits = Request {
            url: self.address.clone(),
            max_bytes: max_bytes.min(room),
            etag: None,
            last_modified: None,
            read: Some(state.read.clone()),
        };
        let answer = async {
            let response = request.send().await.map_err(fetch_error)?;
            if is_redirect(response.status().as_u16()) {
                let place = self.new_place(path, &response, secrets);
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
            Err(ServerError::Fetch(FetchError::TooLarge)) if room < max_bytes => {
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
    fn new_place(&self, path: &str, response: &Response, secrets: &[&str]) -> Option<Url> {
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
        let mut secrets = secrets.iter().copied().chain([&*self.login.password]);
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

/// Without the space around it, and only if it is one line that fits into a header. It can begin with the
/// name of the user, so it can have any letters. A page or an error is none.
fn token(text: &str) -> Option<String> {
    let text = text.trim();
    let is_other = text.starts_with(['<', '[', '{']) || text.contains(char::is_control);
    let is_fit = !is_other && (1..=MAX_TOKEN).contains(&text.len());
    is_fit.then(|| text.to_owned())
}

fn signed(request: RequestBuilder, auth: &str) -> RequestBuilder {
    let value = HeaderValue::from_bytes(format!("GoogleLogin auth={auth}").as_bytes());
    let mut value = value.expect("`token` lets no control character through");
    // Then no log of a library shows it.
    value.set_sensitive(true);
    request.header(AUTHORIZATION, value)
}

fn with_form<'a>(
    request: RequestBuilder,
    values: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> RequestBuilder {
    let form = Serializer::new(String::new()).extend_pairs(values).finish();
    request
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form)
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

    fn login() -> Login {
        Login {
            name: "alice".to_owned(),
            password: "secret".to_owned(),
        }
    }

    fn ids() -> ServerRequest {
        ServerRequest::get("/ids", vec![], 5_000)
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
            let fetcher = ServerFetcher::with_names(address, true, login(), names).unwrap();
            // The login, the token and the question each look the name up.
            let first = fetcher.ask(ids()).await;
            assert_eq!(first.is_ok(), is_public_from == 3);
            assert_eq!(fetcher.ask(ids()).await, blocked);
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
        let fetcher = ServerFetcher::with_names(address, true, login(), names).unwrap();
        assert!(fetcher.ask(ids()).await.is_ok());
    }

    #[tokio::test]
    async fn after_the_limit_of_a_day_nothing_is_asked_until_the_next() {
        let server = a_reader().await;
        let address: Url = server.uri().parse().unwrap();
        // With the login, which has 7 bytes, two answers fit and half a third.
        let fetcher = ServerFetcher {
            max_day: 7 + BODY as u64 * 5 / 2,
            ..ServerFetcher::new(address, true, login()).unwrap()
        };
        for _ in 0..2 {
            assert_eq!(fetcher.ask(ids()).await.map(|body| body.len()), Ok(BODY));
        }
        assert_eq!(fetcher.ask(ids()).await, Err(ServerError::DayLimit));

        fetcher
            .state
            .lock()
            .await
            .read
            .fetch_add(BODY as u64, Ordering::Relaxed);
        let before = server.received_requests().await.unwrap().len();
        assert_eq!(fetcher.ask(ids()).await, Err(ServerError::DayLimit));
        let after = server.received_requests().await.unwrap().len();
        assert_eq!(before, after);

        for hours in [-25, 1] {
            let mut state = fetcher.state.lock().await;
            state.read.store(u64::MAX, Ordering::Relaxed);
            state.since = Timestamp::now() + SignedDuration::from_hours(hours);
            drop(state);
            assert!(fetcher.ask(ids()).await.is_ok(), "{hours}");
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
                ..ServerFetcher::new(address.parse().unwrap(), true, login()).unwrap()
            };
            let timeout = ServerError::Fetch(FetchError::Timeout);
            assert_eq!(fetcher.ask(ids()).await, Err(timeout), "{address}");
        }
    }
}
