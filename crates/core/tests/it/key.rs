//! The fetcher with a key: who gets the key, and what is known after a failure, tried against local servers.

use std::fmt::{Debug, Display};
use std::io::Write;
use std::time::Duration;

use feedstone_core::fetch::{
    AddressError, FetchError, KeyAnswer, KeyError, KeyFetcher, Limits, Reach, SetupError,
};
use feedstone_core::secrets::Secret;
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use wiremock::{MockServer, Request as Received, ResponseTemplate};

use crate::common::{serving, url};
use crate::proxy::{proxy_test_target, with_a_proxy};

const KEY: &str = "sk-made-up";
const LIMITS: Limits = Limits {
    max_bytes: 1_000_000,
    timeout: Duration::from_secs(20),
};
const SHORT: Limits = Limits {
    timeout: Duration::from_millis(500),
    ..LIMITS
};
/// The most of the body of an error.
const MAX_ERROR: usize = 64 * 1024;

fn made(address: &str, reach: Reach) -> Result<KeyFetcher, SetupError> {
    KeyFetcher::new(url(address), reach, Secret::new(KEY))
}

fn fetcher(address: &str) -> KeyFetcher {
    made(address, Reach::ThisComputer).unwrap()
}

/// A question goes the same way, but only the gate can make one: see `gate`.
async fn ask(fetcher: &KeyFetcher, limits: Limits) -> Result<KeyAnswer, KeyError> {
    fetcher.list("/chat", &[], limits).await
}

async fn error(address: &str, limits: Limits) -> Option<KeyError> {
    ask(&fetcher(address), limits).await.err()
}

/// The body of a success.
fn success(answer: Result<KeyAnswer, KeyError>) -> Vec<u8> {
    match answer {
        Ok(KeyAnswer::Success(body)) => body,
        Ok(KeyAnswer::Error { status, .. }) => panic!("status {status}"),
        Err(error) => panic!("{error:?}"),
    }
}

/// The status, the body and the wait of an error.
fn refusal(answer: Result<KeyAnswer, KeyError>) -> (u16, Vec<u8>, Option<Duration>) {
    match answer {
        Ok(KeyAnswer::Error {
            status,
            body,
            retry_after,
            ..
        }) => (status, body, retry_after),
        Ok(KeyAnswer::Success(_)) => panic!("a success"),
        Err(error) => panic!("{error:?}"),
    }
}

async fn received(server: &MockServer) -> Vec<Received> {
    server.received_requests().await.unwrap()
}

#[tokio::test]
async fn the_key_goes_below_the_confirmed_address() {
    for (at, base) in [("", ""), ("/api/v1", "/api/v1"), ("/api/v1/", "/api/v1")] {
        let server = serving(ResponseTemplate::new(200).set_body_string("yes")).await;
        let fetcher = fetcher(&format!("{}{at}", server.uri()));
        let headers = [("anthropic-version", "2026-10-21")];
        let list = fetcher.list("/models?limit=1000&a=b_c", &headers, LIMITS);
        assert_eq!(success(list.await), b"yes");

        let [list] = &received(&server).await[..] else {
            panic!("not one request")
        };
        assert_eq!(list.method, "GET");
        assert_eq!(list.url.path(), format!("{base}/models"));
        assert_eq!(list.url.query(), Some("limit=1000&a=b_c"));
        assert_eq!(list.headers["anthropic-version"], "2026-10-21");
        assert_eq!(list.headers["authorization"], "Bearer sk-made-up");
        assert!(list.body.is_empty());
    }
}

/// An own server can do without.
#[tokio::test]
async fn without_a_key_no_header_is_sent() {
    let server = serving(ResponseTemplate::new(200)).await;
    let fetcher = KeyFetcher::new(url(&server.uri()), Reach::ThisComputer, None).unwrap();
    assert!(ask(&fetcher, LIMITS).await.is_ok());
    let sent = &received(&server).await[0];
    assert!(!sent.headers.contains_key("authorization"));
}

#[test]
fn a_key_that_fits_in_no_header_is_refused() {
    for key in ["a\nb", "a\r\nx-more: b", "a\0", "schlüssel"] {
        let made = KeyFetcher::new(url("https://ai.example"), Reach::Public, Secret::new(key));
        assert_eq!(made.err(), Some(SetupError::BadKey), "{key:?}");
    }
}

#[tokio::test]
async fn no_redirect_gets_the_key() {
    let elsewhere = serving(ResponseTemplate::new(200)).await;
    for status in [301, 302, 303, 307, 308] {
        let expected = match status {
            // It can say where the result is, so the work may have been done.
            303 => KeyError::Unknown(FetchError::Status(303)),
            _ => KeyError::Moved,
        };
        for to in [elsewhere.uri(), "/caught".to_owned()] {
            let redirect = ResponseTemplate::new(status).insert_header("location", &*to);
            let server = serving(redirect).await;
            let error = error(&server.uri(), LIMITS).await;
            assert_eq!(error, Some(expected), "{status} {to}");
            assert_eq!(received(&server).await.len(), 1, "{status} {to}");
        }
    }
    assert!(received(&elsewhere).await.is_empty());
}

#[tokio::test]
async fn no_path_leads_out_of_the_address() {
    let server = serving(ResponseTemplate::new(200)).await;
    let fetcher = fetcher(&format!("{}/api/v1", server.uri()));
    for path in [
        "",
        "/",
        "chat",
        "/../secret",
        "/chat/%2e%2e/secret",
        "//evil.example/chat",
        "/\\evil.example",
        "https://evil.example/",
        ":81/chat",
        ".evil.example/chat",
        "@evil.example/chat",
        "/chat#x",
        "/chat\n",
        "?a=b",
        "/chat?a=b#c",
        "/chat?a=%2e",
        "/chat?a=b?c",
        "/chat?a=b c",
        "/chat?",
    ] {
        let answer = fetcher.list(path, &[], LIMITS).await;
        assert_eq!(answer.err(), Some(KeyError::OutsideAddress), "{path:?}");
    }
    assert!(received(&server).await.is_empty());
}

#[test]
fn an_address_with_a_login_or_a_query_is_refused() {
    for address in [
        "https://alice:secret@ai.example/",
        "https://ai.example/?key=1",
        "https://ai.example/#x",
        "ftp://ai.example/",
        "file:///ai",
    ] {
        for reach in [Reach::Public, Reach::Home, Reach::ThisComputer] {
            let expected = SetupError::Address(AddressError::BadAddress);
            assert_eq!(made(address, reach).err(), Some(expected), "{address}");
        }
    }
}

#[test]
fn http_is_refused_for_a_public_address() {
    let needs_https = Some(SetupError::Address(AddressError::NeedsHttps));
    for address in ["http://ai.example/", "http://192.168.1.2/", "http://[::1]/"] {
        assert_eq!(made(address, Reach::Public).err(), needs_https, "{address}");
    }
    let blocked = Some(SetupError::Address(AddressError::Blocked));
    for host in ["1.1.1.1", "[2606:4700::1111]", "[::ffff:1.1.1.1]"] {
        let address = format!("http://{host}/");
        assert_eq!(made(&address, Reach::Home).err(), blocked, "{host}");
    }
    assert!(made("http://192.168.1.2/", Reach::Home).is_ok());
    assert!(made("https://1.1.1.1/", Reach::Public).is_ok());
    assert_eq!(made("https://10.0.0.1/", Reach::Public).err(), blocked);
}

/// Also with `https`: what may not leave this computer would leave it.
#[test]
fn this_computer_is_only_loopback() {
    let blocked = Some(SetupError::Address(AddressError::Blocked));
    for scheme in ["http", "https"] {
        for host in [
            "192.168.1.2",
            "10.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "1.1.1.1",
            "[::]",
            "[fe80::1]",
            "[fd12:3456::1]",
            "[::ffff:192.168.1.2]",
        ] {
            let address = format!("{scheme}://{host}/");
            assert_eq!(
                made(&address, Reach::ThisComputer).err(),
                blocked,
                "{address}"
            );
        }
        for host in [
            "127.0.0.1",
            "127.1.2.3",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "localhost",
        ] {
            let address = format!("{scheme}://{host}/");
            assert!(made(&address, Reach::ThisComputer).is_ok(), "{address}");
        }
    }
}

#[tokio::test]
async fn a_public_name_that_leads_here_gets_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let fetcher = made(&format!("https://localhost:{port}"), Reach::Public).unwrap();
    let error = ask(&fetcher, LIMITS).await.err();
    assert_eq!(error, Some(KeyError::NotSent(FetchError::BlockedAddress)));
}

/// See `with_a_proxy`.
#[tokio::test]
async fn proxy_variables_get_no_key() {
    if let Some(target) = proxy_test_target() {
        assert!(ask(&fetcher(&target), LIMITS).await.is_ok());
        return;
    }
    let server = serving(ResponseTemplate::new(200)).await;
    with_a_proxy("key::proxy_variables_get_no_key", &server.uri()).await;
    assert_eq!(received(&server).await.len(), 1);
}

/// Reads a request.
async fn hear(stream: &mut TcpStream) {
    let mut heard = Vec::new();
    while !heard.ends_with(b"\r\n\r\n") {
        assert_ne!(stream.read_buf(&mut heard).await.unwrap(), 0);
    }
}

async fn listening() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    (listener, address)
}

/// A server that sends this start to each request, and then `more` again and again. With nothing more it
/// ends the connection.
async fn sending(start: &'static [u8], more: &'static [u8]) -> String {
    let (listener, address) = listening().await;
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                hear(&mut stream).await;
                let mut is_open = stream.write_all(start).await.is_ok();
                while is_open && !more.is_empty() {
                    is_open = stream.write_all(more).await.is_ok();
                    // A small one comes slowly.
                    if more.len() < 100 {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
            });
        }
    });
    address
}

/// The server answers nobody before all have asked.
#[tokio::test]
async fn several_requests_run_at_once() {
    const MANY: usize = 50;
    let (listener, address) = listening().await;
    let server = tokio::spawn(async move {
        let mut streams = Vec::new();
        for _ in 0..MANY {
            let (mut stream, _) = listener.accept().await.unwrap();
            hear(&mut stream).await;
            streams.push(stream);
        }
        for stream in &mut streams {
            let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nyes";
            stream.write_all(answer).await.unwrap();
        }
    });
    let fetcher = std::sync::Arc::new(fetcher(&address));
    let asked: Vec<_> = (0..MANY)
        .map(|_| {
            let fetcher = fetcher.clone();
            tokio::spawn(async move { ask(&fetcher, LIMITS).await })
        })
        .collect();
    for asked in asked {
        assert_eq!(success(asked.await.unwrap()), b"yes");
    }
    server.await.unwrap();
}

fn packed(length: usize) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(&vec![b'a'; length]).unwrap();
    packed.finish().unwrap()
}

#[tokio::test]
async fn a_bomb_stops_at_the_limit() {
    let too_large = Err(KeyError::Unknown(FetchError::TooLarge));
    for (status, length, expected) in [
        (200, LIMITS.max_bytes, Ok(LIMITS.max_bytes)),
        (200, LIMITS.max_bytes + 1, too_large),
        (200, 5_000_000, too_large),
        (400, 5_000_000, Ok(MAX_ERROR)),
    ] {
        let bomb = ResponseTemplate::new(status)
            .insert_header("content-encoding", "gzip")
            .set_body_bytes(packed(length));
        let server = serving(bomb).await;
        let answer = ask(&fetcher(&server.uri()), LIMITS).await;
        let found = answer.map(|answer| match answer {
            KeyAnswer::Success(body) | KeyAnswer::Error { body, .. } => body.len(),
        });
        assert_eq!(found, expected, "{status} {length}");
    }
}

#[tokio::test]
async fn the_body_of_an_error_is_read_and_limited() {
    let statuses = [400, 401, 402, 403, 404, 408, 429, 500, 503].map(|status| (status, 10));
    let lengths = [0, MAX_ERROR, MAX_ERROR + 1, 300_000].map(|length| (400, length));
    for (status, length) in statuses.into_iter().chain(lengths) {
        let failed = ResponseTemplate::new(status).set_body_bytes(vec![b'a'; length]);
        let server = serving(failed).await;
        let (found, body, _) = refusal(ask(&fetcher(&server.uri()), LIMITS).await);
        assert_eq!((found, body.len()), (status, length.min(MAX_ERROR)));
        assert_eq!(received(&server).await.len(), 1, "it was repeated");
    }
}

/// The status says enough, so that a refusal does not count as paid.
#[tokio::test]
async fn an_error_without_an_end_keeps_its_status() {
    const START: &[u8] = b"HTTP/1.1 429 Busy\r\nretry-after: 7\r\n\r\nabc";
    const CUT: &[u8] = b"HTTP/1.1 429 Busy\r\nretry-after: 7\r\ncontent-length: 9\r\n\r\nabc";
    for (start, more) in [(START, &b"a"[..]), (START, &[b'a'; 10_000]), (CUT, b"")] {
        // The body gets a tenth of it.
        let limits = Limits {
            timeout: Duration::from_secs(5),
            ..LIMITS
        };
        let address = sending(start, more).await;
        let (status, body, wait) = refusal(ask(&fetcher(&address), limits).await);
        assert_eq!((status, wait), (429, Some(Duration::from_secs(7))));
        assert!(body.starts_with(b"abc"));
        assert!(body.len() <= MAX_ERROR);
    }
}

/// Every other status leaves open whether the work was done, so it counts as paid.
#[tokio::test]
async fn only_the_200s_are_a_success_and_only_the_400s_and_500s_an_error() {
    let answer = async |status: u16| {
        // These two have no body.
        let body = if matches!(status, 101 | 304) {
            ""
        } else {
            "abc"
        };
        let start = format!("HTTP/1.1 {status} X\r\n\r\n{body}").leak();
        let address = sending(start.as_bytes(), b"").await;
        ask(&fetcher(&address), LIMITS).await
    };
    for status in [101, 300, 304, 305, 399, 600, 999] {
        let expected = KeyError::Unknown(FetchError::Status(status));
        assert_eq!(answer(status).await.err(), Some(expected), "{status}");
    }
    for status in [200, 299] {
        assert_eq!(success(answer(status).await), b"abc");
    }
    for status in [400, 599] {
        let expected = (status, b"abc".to_vec(), None);
        assert_eq!(refusal(answer(status).await), expected);
    }
}

/// It can have done the work, so it counts as paid.
#[tokio::test]
async fn a_success_that_does_not_end_well_is_unknown() {
    for (start, more, expected) in [
        (
            &b"HTTP/1.1 200 OK\r\n\r\n"[..],
            &b"a"[..],
            FetchError::Timeout,
        ),
        (
            b"HTTP/1.1 200 OK\r\n\r\n",
            &[b'a'; 10_000],
            FetchError::TooLarge,
        ),
        // It stops in the middle: of the body, of a part, of the headers, and before all.
        (
            b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nabc",
            b"",
            FetchError::Network,
        ),
        (
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n9\r\nabc",
            b"",
            FetchError::Network,
        ),
        (b"HTTP/1.1 200 OK\r\ncontent-", b"", FetchError::Network),
        (b"", b"", FetchError::Network),
        // Packed in a way that nobody asked for.
        (
            b"HTTP/1.1 200 OK\r\ncontent-encoding: br\r\ncontent-length: 1\r\n\r\na",
            b"",
            FetchError::Network,
        ),
    ] {
        let limits = match expected {
            FetchError::Timeout => SHORT,
            _ => LIMITS,
        };
        let limits = Limits {
            max_bytes: 100_000,
            ..limits
        };
        let address = sending(start, more).await;
        let error = error(&address, limits).await;
        let start = String::from_utf8_lossy(start);
        assert_eq!(error, Some(KeyError::Unknown(expected)), "{start}");
    }
}

#[tokio::test]
async fn a_server_that_never_answers_is_unknown() {
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600));
    let server = serving(slow).await;
    let error = error(&server.uri(), SHORT).await;
    assert_eq!(error, Some(KeyError::Unknown(FetchError::Timeout)));
}

/// Nobody listens there.
#[tokio::test]
async fn without_a_connection_nothing_was_sent() {
    let (listener, address) = listening().await;
    drop(listener);
    let error = error(&address, LIMITS).await;
    assert_eq!(error, Some(KeyError::NotSent(FetchError::Network)));
}

/// What a server asks us to wait, in seconds, rounded up.
async fn wait(headers: &[(&str, &str)]) -> Option<u64> {
    let mut answer = ResponseTemplate::new(429);
    for (name, value) in headers {
        answer = answer.append_header(*name, *value);
    }
    let server = serving(answer).await;
    let (_, _, wait) = refusal(ask(&fetcher(&server.uri()), LIMITS).await);
    let wait = wait?;
    Some(wait.as_millis().div_ceil(1_000) as u64)
}

const FOREVER: u64 = u32::MAX as u64;

#[tokio::test]
async fn an_impossible_retry_after_is_no_harm() {
    for (value, expected) in [
        ("0", Some(0)),
        ("60", Some(60)),
        ("Tue, 01 Dec 2020 00:00:00 GMT", Some(0)),
        ("Fri, 31 Dec 9999 23:59:59 GMT", Some(FOREVER)),
        ("99999999999999999999999999", Some(FOREVER)),
        ("-1", None),
        ("+1", None),
        ("1.5", None),
        ("1e9", None),
        ("", None),
        ("soon", None),
        ("Tue, 99 Dec 2020 99:00:00 GMT", None),
    ] {
        let found = wait(&[("retry-after", value)]).await;
        assert_eq!(found, expected, "{value}");
    }
}

#[tokio::test]
async fn a_reset_can_be_in_seconds_and_in_milliseconds() {
    let now = Timestamp::now();
    let (seconds, millis) = (now.as_second(), now.as_millisecond());
    for (value, about) in [
        ((seconds + 600).to_string(), Some(600)),
        ((millis + 600_000).to_string(), Some(600)),
        // It passed.
        ((seconds - 600).to_string(), Some(0)),
        ((millis - 600_000).to_string(), Some(0)),
        ("0".to_owned(), Some(0)),
        ("99999999999999999999999999".to_owned(), Some(FOREVER)),
        (u64::MAX.to_string(), Some(FOREVER)),
        (i64::MAX.to_string(), Some(FOREVER)),
        ("-1".to_owned(), None),
        ("1m30s".to_owned(), None),
        (String::new(), None),
    ] {
        let found = wait(&[("x-ratelimit-reset", &value)]).await;
        // The test needs some time itself.
        let is_near = match (found, about) {
            (Some(found), Some(about)) => (about.saturating_sub(60)..=about).contains(&found),
            (found, about) => found == about,
        };
        assert!(is_near, "{value}: {found:?}");
    }
}

#[tokio::test]
async fn retry_after_comes_first() {
    let reset = (Timestamp::now().as_millisecond() + 600_000).to_string();
    let reset = ("x-ratelimit-reset", &*reset);
    let both = [reset, ("retry-after", "7")];
    assert_eq!(wait(&both).await, Some(7));
    // One that says nothing hides nothing.
    let found = wait(&[reset, ("retry-after", "soon")]).await;
    assert!(found.is_some_and(|wait| wait > 500));
}

#[tokio::test]
async fn it_is_known_whether_to_ask_again() {
    for (value, expected) in [
        (Some("false"), Some(false)),
        (Some("true"), Some(true)),
        (Some("maybe"), None),
        (None, None),
    ] {
        let mut answer = ResponseTemplate::new(429);
        if let Some(value) = value {
            answer = answer.insert_header("x-should-retry", value);
        }
        let server = serving(answer).await;
        let Ok(KeyAnswer::Error { should_retry, .. }) = ask(&fetcher(&server.uri()), LIMITS).await
        else {
            panic!("no error")
        };
        assert_eq!(should_retry, expected, "{value:?}");
    }
}

/// Fails to compile when one of these types gets a `Debug` or `Display`: then two traits fit.
#[test]
fn what_holds_the_key_cannot_be_printed() {
    trait Unprinted<Way> {
        fn check() {}
    }
    struct WithDebug;
    struct WithDisplay;
    impl<T> Unprinted<()> for T {}
    impl<T: Debug> Unprinted<WithDebug> for T {}
    impl<T: Display> Unprinted<WithDisplay> for T {}
    <Secret as Unprinted<_>>::check();
    <KeyFetcher as Unprinted<_>>::check();
    // The server can send the key back.
    <KeyAnswer as Unprinted<_>>::check();
}
