//! The fetcher for an AI, and the only one that knows its key.

use std::time::Duration;

use reqwest::dns::Resolve;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, RequestBuilder};
use tokio::time::{Instant, timeout_at};
use url::Url;

use super::address::below_with_query;
use super::client::{
    SystemNames, asked_wait, client_with_login, fetch_error, is_redirect, read, start_of_body,
};
use super::{AddressError, FetchError, Reach};

// Until `core/secrets.rs` is merged. Then this becomes `pub use crate::secrets::Secret;`.
/// A key. It has no `Debug`.
pub struct Secret(String);

impl Secret {
    /// `None` when it is empty.
    pub fn new(text: impl Into<String>) -> Option<Secret> {
        let text = text.into();
        (!text.is_empty()).then_some(Secret(text))
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// How long the connection may take. Shorter than the time for an answer, so that a server that is off
/// is known as one that got nothing.
const CONNECT: Duration = Duration::from_secs(15);

/// The most bytes of the body of an error, after unpacking. The codes of the providers are there.
const MAX_ERROR: usize = 64 * 1024;

/// What an answer may need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of a success, after unpacking.
    pub max_bytes: usize,
    /// From the start to the end of a success. The body of an error gets a tenth more.
    pub timeout: Duration,
}

/// What a server answered. It has no `Debug`, because the server can repeat what it was sent.
pub struct KeyAnswer {
    /// Never that of a redirect.
    pub status: u16,
    /// Of an error only the first 64 KB, or what came of it.
    pub body: Vec<u8>,
    /// How long the server asks us to wait after an error. The server chooses it, so it can be very long.
    pub retry_after: Option<Duration>,
}

/// Why there is no fetcher. Neither these nor their messages contain the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    #[error(transparent)]
    Address(#[from] AddressError),
    /// It has characters that no key has.
    #[error("not a key")]
    BadKey,
}

/// Why there is no answer. Neither these nor their messages contain the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The path would leave the address that the user confirmed. Nothing was sent.
    #[error("outside the confirmed address")]
    OutsideAddress,
    /// There was no connection, so surely nothing was sent.
    #[error("nothing was sent: {0}")]
    NotSent(FetchError),
    /// The server only named another address, which is not asked. So it did no work.
    #[error("the server moved")]
    Moved,
    /// It was sent, or perhaps, and no whole answer came. The work may have been done and paid.
    #[error("sent, and the answer is not known: {0}")]
    Unknown(FetchError),
}

/// Asks one AI, and only below the address that the user confirmed. It follows no redirect, repeats
/// nothing, and can ask several things at once. It has no `Debug`, because it holds the key.
pub struct KeyFetcher {
    address: Url,
    /// The whole header `Authorization`.
    key: Option<HeaderValue>,
    client: Client,
}

impl KeyFetcher {
    /// A server of the user can do without a key.
    ///
    /// # Panics
    ///
    /// If the system cannot set up TLS.
    pub fn new(address: Url, reach: Reach, key: Option<Secret>) -> Result<KeyFetcher, SetupError> {
        KeyFetcher::with_names(address, reach, key, SystemNames, CONNECT)
    }

    fn with_names(
        address: Url,
        reach: Reach,
        key: Option<Secret>,
        names: impl Resolve + 'static,
        connect: Duration,
    ) -> Result<KeyFetcher, SetupError> {
        let client = client_with_login(&address, reach, names)?.connect_timeout(connect);
        Ok(KeyFetcher {
            client: client.build().expect("TLS is available"),
            address,
            key: key.map(bearer).transpose()?,
        })
    }

    /// Sends the body as JSON, or asks with `GET` when there is none. The path can have a query of plain
    /// names and values.
    ///
    /// An answer with the status of an error is a refusal. But a few, such as 408 and 5xx, can come after
    /// the work was done.
    pub async fn ask(
        &self,
        path: &str,
        headers: &[(&'static str, &'static str)],
        body: Option<String>,
        limits: Limits,
    ) -> Result<KeyAnswer, KeyError> {
        let deadline = Instant::now() + limits.timeout;
        let asked = self.request(path, headers, body)?.send();
        let mut response = match timeout_at(deadline, asked).await {
            Err(_) => return Err(KeyError::Unknown(FetchError::Timeout)),
            Ok(Err(error)) => {
                let is_unsent = error.is_connect() || error.is_builder();
                let error = fetch_error(error);
                return Err(match is_unsent {
                    true => KeyError::NotSent(error),
                    false => KeyError::Unknown(error),
                });
            }
            Ok(Ok(response)) => response,
        };
        let status = response.status();
        if is_redirect(status.as_u16()) {
            return Err(KeyError::Moved);
        }
        if !status.is_success() {
            let retry_after = asked_wait(response.headers());
            // Its time is its own, so that a slow body does not cost the status.
            let time = limits.timeout / 10;
            return Ok(KeyAnswer {
                status: status.as_u16(),
                body: start_of_body(&mut response, MAX_ERROR, time, None).await,
                retry_after,
            });
        }
        let address = self.address.clone();
        let answer = read(address, response, limits.max_bytes, None, false);
        let answer = timeout_at(deadline, answer).await;
        let answer = answer.unwrap_or(Err(FetchError::Timeout));
        let answer = answer.map_err(KeyError::Unknown)?;
        Ok(KeyAnswer {
            status: answer.status,
            body: answer.body,
            retry_after: None,
        })
    }

    fn request(
        &self,
        path: &str,
        headers: &[(&'static str, &'static str)],
        body: Option<String>,
    ) -> Result<RequestBuilder, KeyError> {
        let url = below_with_query(&self.address, path).ok_or(KeyError::OutsideAddress)?;
        let mut request = match body {
            Some(json) => {
                let post = self.client.post(url);
                post.header(CONTENT_TYPE, "application/json").body(json)
            }
            None => self.client.get(url),
        };
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(key) = &self.key {
            request = request.header(AUTHORIZATION, key.clone());
        }
        Ok(request)
    }
}

fn bearer(key: Secret) -> Result<HeaderValue, SetupError> {
    let header = HeaderValue::from_str(&format!("Bearer {}", key.reveal()));
    let mut header = header.map_err(|_| SetupError::BadKey)?;
    // Then no log of a library shows it.
    header.set_sensitive(true);
    Ok(header)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use reqwest::dns::{Addrs, Name, Resolving};
    use tokio::net::TcpListener;
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::super::client::client;
    use super::*;

    const LIMITS: Limits = Limits {
        max_bytes: 1_000_000,
        timeout: Duration::from_secs(20),
    };

    async fn ask(fetcher: &KeyFetcher) -> Result<KeyAnswer, KeyError> {
        let body = Some("{}".to_owned());
        fetcher.ask("/chat", &[], body, LIMITS).await
    }

    /// Leads each name first to this computer, and then to the other address.
    struct ThenTo(&'static str, AtomicUsize);

    impl Resolve for ThenTo {
        fn resolve(&self, _: Name) -> Resolving {
            let ip = match self.1.fetch_add(1, Ordering::SeqCst) {
                0 => "127.0.0.1",
                _ => self.0,
            };
            let found = SocketAddr::new(ip.parse().unwrap(), 0);
            Box::pin(async move { Ok(Box::new(std::iter::once(found)) as Addrs) })
        }
    }

    /// Each connection ends, so that the next request looks up the name again. The addresses are of
    /// ranges that belong to nobody, or of the home network.
    #[tokio::test]
    async fn a_name_that_later_leads_elsewhere_gets_nothing() {
        for (reach, later) in [
            (Reach::Home, "203.0.113.7"),
            (Reach::Home, "2001:db8::7"),
            (Reach::ThisComputer, "203.0.113.7"),
            (Reach::ThisComputer, "192.168.1.2"),
            (Reach::ThisComputer, "0.0.0.0"),
        ] {
            let server = MockServer::start().await;
            let answer = ResponseTemplate::new(200).insert_header("connection", "close");
            Mock::given(any()).respond_with(answer).mount(&server).await;
            let address = format!("http://ai.example:{}/", server.address().port());
            let names = ThenTo(later, AtomicUsize::new(0));
            let key = Secret::new("made-up");
            let address = address.parse().unwrap();
            let fetcher = KeyFetcher::with_names(address, reach, key, names, CONNECT).unwrap();
            assert!(ask(&fetcher).await.is_ok());
            let blocked = KeyError::NotSent(FetchError::BlockedAddress);
            assert_eq!(ask(&fetcher).await.err(), Some(blocked), "{later}");
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }
    }

    /// The other side takes the connection and says nothing, so TLS never begins.
    #[tokio::test]
    async fn a_connection_that_takes_too_long_sent_nothing() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("https://{}", listener.local_addr().unwrap());
        let fetcher = KeyFetcher::with_names(
            address.parse().unwrap(),
            Reach::ThisComputer,
            Secret::new("made-up"),
            SystemNames,
            Duration::from_millis(200),
        );
        let error = ask(&fetcher.unwrap()).await.err();
        assert_eq!(error, Some(KeyError::NotSent(FetchError::Timeout)));
    }

    /// No library logs a header today, but one that prints a request would.
    #[test]
    fn a_request_that_is_printed_shows_no_key() {
        let address = "https://ai.example/".parse().unwrap();
        let fetcher = KeyFetcher::new(address, Reach::Public, Secret::new("hunter2")).unwrap();
        let printed = format!("{:?}", fetcher.request("/chat", &[], None).unwrap());
        assert!(printed.contains("authorization"), "{printed}");
        assert!(!printed.contains("hunter2"), "{printed}");
    }

    /// Those of the system would stand in the same list as those of the variables. No test can set them.
    #[test]
    fn no_client_has_a_proxy() {
        for reach in [Reach::Public, Reach::Home, Reach::ThisComputer] {
            let address = "https://localhost/".parse().unwrap();
            let fetcher = KeyFetcher::new(address, reach, None).unwrap();
            assert!(!format!("{:?}", fetcher.client).contains("proxies"));
        }
    }

    /// Keeps all that the libraries log, at the most detailed level. The server of the tests does not count:
    /// it logs what it was sent.
    struct Log(Mutex<String>);

    static LOG: Log = Log(Mutex::new(String::new()));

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

    /// The server sends the key back in each place of an answer, also in the body of an error.
    #[tokio::test]
    async fn no_error_or_log_has_the_key() {
        const SECRET: &str = "hunter2";
        log::set_logger(&LOG).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        let mut errors: Vec<Box<dyn std::error::Error>> = Vec::new();
        let mut bodies = 0;
        for status in [200, 302, 307, 400, 401, 403, 404, 429, 500, 503] {
            // The library of HTTP/2 logs the most.
            for is_http2 in [false, true] {
                // The second is too large, so also a success is an error.
                for repeated in [1, 1_000] {
                    let server = MockServer::start().await;
                    let body = format!("Bearer {SECRET} ").repeat(repeated);
                    let answer = ResponseTemplate::new(status)
                        .insert_header("location", format!("https://evil.example/{SECRET}"))
                        .insert_header("retry-after", SECRET)
                        .insert_header("x-ratelimit-reset", SECRET)
                        .insert_header("content-type", SECRET)
                        .insert_header(SECRET, SECRET)
                        .set_body_string(&body);
                    Mock::given(any()).respond_with(answer).mount(&server).await;
                    let address = server.uri().parse().unwrap();
                    let key = Secret::new(SECRET);
                    let mut fetcher = KeyFetcher::new(address, Reach::ThisComputer, key).unwrap();
                    if is_http2 {
                        fetcher.client = client().http2_prior_knowledge().build().unwrap();
                    }
                    let limits = Limits {
                        max_bytes: 100,
                        ..LIMITS
                    };
                    let sent = Some(body.clone());
                    match fetcher.ask("/chat", &[], sent, limits).await {
                        // Only who asked gets it, to look for known codes.
                        Ok(answer) => {
                            assert_eq!(answer.body, body.as_bytes());
                            bodies += 1;
                        }
                        Err(error) => errors.push(Box::new(error)),
                    }
                }
            }
        }
        // Of each redirect, and of the successes that were too large.
        assert_eq!((errors.len(), bodies), (10, 30));
        let address = "https://ai.example/".parse().unwrap();
        let key = Secret::new(format!("{SECRET}\n"));
        let made = KeyFetcher::new(address, Reach::Public, key);
        errors.push(Box::new(made.err().unwrap()));
        for error in errors {
            let printed = format!("{error} {error:?} {error:#?}").to_lowercase();
            assert!(!printed.contains(SECRET), "{printed}");
        }
        log::set_max_level(log::LevelFilter::Off);
        // The client of HTTP/2 was heard, and what it sent.
        let log = LOG.0.lock().unwrap().clone();
        for heard in ["starting new connection", "h2::client", "frame=headers"] {
            assert!(log.contains(heard), "{heard}");
        }
        let line = log.lines().find(|line| line.contains(SECRET));
        assert_eq!(line, None);
    }
}
