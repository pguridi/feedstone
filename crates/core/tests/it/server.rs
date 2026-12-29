//! The fetcher with a login: who gets the password and the tokens, tried against local servers.

use std::fmt::{Debug, Display};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use feedstone_core::fetch::{Account, FetchError, Fetcher, Request, ServerError, ServerFetcher};
use feedstone_core::sync::protocol::{self, ItemId, Kind, Mark, add_feed, feeds, items, set_mark};
use flate2::Compression;
use flate2::write::GzEncoder;
use tokio::io::AsyncReadExt;
use wiremock::matchers::{any, header, path};
use wiremock::{Mock, MockServer, Request as Received, Respond, ResponseTemplate};

use crate::common::url;
use crate::proxy::{proxy_test_target, with_a_proxy};

const PASSWORD: &str = "pa&ss=wörd+%41";
const AUTH: &str = "alice/0000000000000000000000000000000000000000";
const LOGIN: &str = "/accounts/ClientLogin";
const TOKEN: &str = "/reader/api/0/token";
const FEEDS: &str = "/reader/api/0/subscription/list";
const EDIT: &str = "/reader/api/0/edit-tag";
const REDIRECTS: [u16; 5] = [301, 302, 303, 307, 308];
/// What a server says to a login or token that it does not take.
const UNAUTHORIZED: ServerError = ServerError::Status {
    status: 401,
    retry_after: None,
};

fn account() -> Account {
    account_with(PASSWORD)
}

fn account_with(password: &str) -> Account {
    Account {
        name: "alice".to_owned(),
        password: password.to_owned(),
    }
}

fn fetcher(address: &str) -> ServerFetcher {
    ServerFetcher::new(url(address), true, account()).unwrap()
}

/// Marks an article as read.
fn edit() -> protocol::Request {
    let (_, request) = set_mark(&[ItemId(1)], Mark::Read, true).next().unwrap();
    request
}

fn text(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(body)
}

async fn route(server: &MockServer, at: &str, answer: impl Respond + 'static) {
    let mock = Mock::given(path(at)).respond_with(answer);
    mock.mount(server).await;
}

/// A server that answers as FreshRSS did, to every request. What is mounted later counts only with a
/// higher priority.
async fn a_reader() -> MockServer {
    let server = MockServer::start().await;
    let known = [
        (LOGIN, include_str!("sync/freshrss/login.txt")),
        (TOKEN, include_str!("sync/freshrss/token.txt")),
        (FEEDS, "feeds"),
        (EDIT, "OK"),
    ];
    for (at, body) in known {
        let mock = Mock::given(path(at)).respond_with(text(body));
        mock.with_priority(9).mount(&server).await;
    }
    server
}

async fn received(server: &MockServer) -> Vec<Received> {
    server.received_requests().await.unwrap()
}

/// How often a path was asked.
async fn count(server: &MockServer, at: &str) -> usize {
    let received = received(server).await;
    received.iter().filter(|sent| sent.url.path() == at).count()
}

fn form(sent: &Received) -> Vec<(String, String)> {
    let pairs = url::form_urlencoded::parse(&sent.body);
    pairs.into_owned().collect()
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_owned(), value.to_owned())
}

#[tokio::test]
async fn header_and_token_go_with_every_post_after_one_login() {
    let server = a_reader().await;
    let fetcher = fetcher(&server.uri());
    assert_eq!(fetcher.ask(&feeds()).await.unwrap(), "feeds");
    assert_eq!(fetcher.ask(&edit()).await.unwrap(), "OK");
    fetcher.start_sync().await;
    assert_eq!(fetcher.ask(&edit()).await.unwrap(), "OK");

    let received = received(&server).await;
    let paths: Vec<_> = received.iter().map(|sent| sent.url.path()).collect();
    assert_eq!(paths, [LOGIN, TOKEN, FEEDS, EDIT, EDIT]);

    let [login, token, feeds, edit, _] = &received[..] else {
        unreachable!()
    };
    assert_eq!(login.method, "POST");
    assert_eq!(login.url.query(), None);
    assert!(!login.headers.contains_key("authorization"));
    let sent = form(login);
    assert_eq!(sent, [pair("Email", "alice"), pair("Passwd", PASSWORD)]);
    for sent in [token, feeds, edit] {
        let auth = format!("GoogleLogin auth={AUTH}");
        assert_eq!(sent.headers["authorization"], auth.as_str());
    }
    assert_eq!(feeds.method, "GET");
    assert_eq!(feeds.url.query(), Some("output=json"));
    assert!(feeds.body.is_empty());
    assert_eq!(edit.method, "POST");
    assert_eq!(edit.url.query(), None);
    let token = "0000000000000000000000000000000000000000ZZZZZZZZZZZZZZZZZ";
    assert_eq!(
        form(edit),
        [
            pair("a", "user/-/state/com.google/read"),
            pair("i", "1"),
            pair("T", token)
        ]
    );
}

#[tokio::test]
async fn no_redirect_gets_the_login() {
    let elsewhere = a_reader().await;
    for status in REDIRECTS {
        for at in [LOGIN, TOKEN, FEEDS, EDIT] {
            for to in [format!("{}{at}", elsewhere.uri()), "/caught".to_owned()] {
                let server = a_reader().await;
                let redirect = ResponseTemplate::new(status).insert_header("location", &*to);
                route(&server, at, redirect).await;
                let fetcher = fetcher(&server.uri());
                let request = if at.ends_with("edit-tag") {
                    edit()
                } else {
                    feeds()
                };
                let error = fetcher.ask(&request).await.unwrap_err();
                let is_moved = matches!(error, ServerError::Moved(_));
                assert!(is_moved, "{status} {at} {to}: {error:?}");
                assert_eq!(count(&server, "/caught").await, 0, "{status} {at}");
                assert_eq!(count(&server, at).await, 1, "{status} {at}");
            }
        }
    }
    assert!(received(&elsewhere).await.is_empty());
}

/// The address in the error, after a redirect of each request that a sync sends.
async fn new_places(server: &MockServer, password: &str, location: &str) -> Vec<Option<String>> {
    let mut places = Vec::new();
    for at in [LOGIN, TOKEN, EDIT] {
        server.reset().await;
        let location = location.replace("{at}", at);
        let redirect = ResponseTemplate::new(301).insert_header("location", location.as_bytes());
        route(server, &format!("/rss{at}"), redirect).await;
        route(
            server,
            &format!("/rss{LOGIN}"),
            text("LSID=null\nAuth=alice/s3cretAuth"),
        )
        .await;
        route(server, &format!("/rss{TOKEN}"), text("alice/s3cretToken")).await;
        let address = url(&format!("{}/rss/", server.uri()));
        let fetcher = ServerFetcher::new(address, true, account_with(password)).unwrap();
        match fetcher.ask(&edit()).await {
            Err(ServerError::Moved(place)) => places.push(place.map(String::from)),
            other => panic!("{location}: {other:?}"),
        }
    }
    places
}

/// All of it but the scheme is what the user confirmed, so it is told whatever the password is.
#[tokio::test]
async fn a_server_that_moved_to_https_says_so() {
    let server = MockServer::start().await;
    let own = server.address();
    for password in [PASSWORD, "wörd", "1", "https", ""] {
        for host in [own.to_string(), own.ip().to_string()] {
            let location = format!("https://bob:x@{host}/rss{{at}}?a=b#c");
            let expected = Some(format!("https://{host}/rss/"));
            let places = new_places(&server, password, &location).await;
            assert_eq!(places, vec![expected; 3], "{password}");
        }
    }
}

/// The server can write there what it was sent, in more disguises than anybody can look for.
#[tokio::test]
async fn any_other_new_address_is_not_told() {
    let server = MockServer::start().await;
    let own = server.address();
    let (host, port) = (own.ip(), own.port());
    // The password, each token, and the password backwards.
    for secret in ["Hunter2", "s3cretAuth", "s3cretToken", "2retnuH"] {
        for location in [
            format!("https://x.example/{secret}/rss{{at}}"),
            format!("https://{secret}.x.example/rss{{at}}"),
            format!("https://{host}/{secret}/rss{{at}}"),
            format!("https://{host}/rss/{secret}"),
        ] {
            let places = new_places(&server, "Hunter2", &location).await;
            assert_eq!(places, [None, None, None], "{location}");
        }
    }
    for location in [
        "https://wörd.x.example/rss{at}".to_owned(),
        "https://xn--wrd-sna.x.example/rss{at}".to_owned(),
        format!("https://{host}:1234/rss{{at}}"),
        // Nothing new, or worse than before.
        format!("http://{own}/rss{{at}}"),
        format!("http://{host}/rss{{at}}"),
        format!("ftp://{host}:{port}/rss{{at}}"),
        "/rss{at}".to_owned(),
        "file:///etc/passwd".to_owned(),
        "javascript:alert(1)".to_owned(),
        "http://".to_owned(),
    ] {
        let places = new_places(&server, "wörd", &location).await;
        assert_eq!(places, [None, None, None], "{location}");
    }
}

#[tokio::test]
async fn it_asks_only_below_the_confirmed_address() {
    let server = MockServer::start().await;
    let fetcher = fetcher(&format!("{}/api/greader.php", server.uri()));
    for path in [
        "",
        "/",
        "reader",
        "/..",
        "/../secret",
        "../secret",
        "/reader/../../secret",
        "/reader/./api",
        "/reader/%2e%2e/%2e%2e/secret",
        "/reader/%2E./secret",
        "/reader/.%2e/secret",
        "/%2e%2e/secret",
        "/reader%2f..%2fsecret",
        "//evil.example/reader",
        "/reader//api",
        "/reader/",
        "\\\\evil.example\\reader",
        "/\\evil.example/reader",
        "/reader\\..\\..\\secret",
        "https://evil.example/",
        "http:evil.example",
        ":81/reader",
        ".evil.example/reader",
        "@evil.example/reader",
        "/reader?x=1",
        "/reader#x",
        "/reader\t/..",
        "/reader\n",
        "/ré/ader",
    ] {
        for request in [feeds(), edit()] {
            let mut request = request;
            request.path = path;
            let answer = fetcher.ask(&request).await;
            assert_eq!(answer, Err(ServerError::OutsideAddress), "{path:?}");
        }
    }
    assert!(received(&server).await.is_empty());
}

/// With and without a slash at the end, and whatever a value holds.
#[tokio::test]
async fn every_request_begins_with_the_whole_address() {
    for (at, base) in [
        ("", ""),
        ("/", ""),
        ("/api/greader.php", "/api/greader.php"),
        ("/api/greader.php/", "/api/greader.php"),
        ("/a/../b/%2e%2e/c", "/c"),
    ] {
        let server = MockServer::start().await;
        route(
            &server,
            &format!("{base}{LOGIN}"),
            text(&format!("LSID=null\nAuth={AUTH}")),
        )
        .await;
        route(&server, &format!("{base}{TOKEN}"), text("token")).await;
        route(
            &server,
            &format!("{base}/reader/api/0/subscription/edit"),
            text("OK"),
        )
        .await;
        let fetcher = fetcher(&format!("{}{at}", server.uri()));
        let strange = "https://a.example/../%2e%2e/?a=b&c=d+e#f@evil.example";
        let request = add_feed(&url(strange), Some("../../x?a=b&c=d#e\\ñ")).unwrap();
        assert_eq!(fetcher.ask(&request).await.as_deref(), Ok("OK"), "{at}");
        let received = received(&server).await;
        let sent = form(received.last().unwrap());
        let address = format!("feed/{}", url(strange));
        let folder = "user/-/label/../../x?a=b&c=d#e\\ñ";
        let expected = [
            pair("ac", "subscribe"),
            pair("s", &address),
            pair("a", folder),
            pair("T", "token"),
        ];
        assert_eq!(sent, expected);
        // One more slash is another place.
        assert_eq!(received.len(), 3);
    }
}

#[test]
fn an_address_with_a_login_or_a_query_is_refused() {
    for address in [
        "https://alice@reader.example/",
        "https://alice:secret@reader.example/",
        "https://:secret@reader.example/",
        "https://reader.example/?token=1",
        "https://reader.example/?",
        "https://reader.example/#x",
        "ftp://reader.example/",
        "file:///reader",
        "data:text/plain,x",
    ] {
        for is_home in [true, false] {
            let error = ServerFetcher::new(url(address), is_home, account()).err();
            assert_eq!(error, Some(ServerError::BadAddress), "{address}");
        }
    }
}

#[test]
fn http_is_refused_for_a_public_address() {
    let error = |address: &str, is_home| ServerFetcher::new(url(address), is_home, account()).err();
    // Not confirmed as a server at home, whatever it is.
    for address in ["http://reader.example/", "http://192.168.1.2/"] {
        assert_eq!(error(address, false), Some(ServerError::NeedsHttps));
    }
    let blocked = Some(ServerError::Fetch(FetchError::BlockedAddress));
    for host in [
        "1.1.1.1",
        "16843009",
        "0x1.1.1.1",
        "[2606:4700::1111]",
        "[::ffff:1.1.1.1]",
        // They are not public either, but lead over the internet to somebody.
        "[2002:101:101::1]",
        "[2001::1]",
        "[64:ff9b::101:101]",
        "[64:ff9b::c0a8:102]",
        "192.88.99.1",
        "203.0.113.1",
        "224.0.0.1",
        "255.255.255.255",
        "0.0.0.0",
        "[::]",
        "[ff02::1]",
    ] {
        assert_eq!(error(&format!("http://{host}/"), true), blocked, "{host}");
    }
    for host in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.2",
        "169.254.1.1",
        "100.64.0.1",
        "[::1]",
        "[fd12:3456::1]",
        "[fe80::1]",
        "[::ffff:192.168.1.2]",
        "nas.local",
    ] {
        assert_eq!(error(&format!("http://{host}/"), true), None, "{host}");
    }
}

/// The certificate proves who a server is, so one that was confirmed at home may be anywhere. One that
/// was not is held to public addresses.
#[test]
fn with_https_only_a_server_at_home_may_have_any_address() {
    for (address, is_home, is_allowed) in [
        ("https://192.168.1.2/", true, true),
        ("https://1.1.1.1/", true, true),
        ("https://1.1.1.1/", false, true),
        ("https://192.168.1.2/", false, false),
        ("https://[::1]/", false, false),
    ] {
        let made = ServerFetcher::new(url(address), is_home, account());
        assert_eq!(made.is_ok(), is_allowed, "{address} {is_home}");
    }
}

#[tokio::test]
async fn a_name_on_this_computer_needs_the_confirmation() {
    let server = a_reader().await;
    let port = server.address().port();
    let at_home = fetcher(&format!("http://localhost:{port}"));
    assert_eq!(at_home.ask(&feeds()).await.as_deref(), Ok("feeds"));

    let address = url(&format!("https://localhost:{port}"));
    let outside = ServerFetcher::new(address, false, account()).unwrap();
    let blocked = ServerError::Fetch(FetchError::BlockedAddress);
    assert_eq!(outside.ask(&feeds()).await, Err(blocked));
}

/// The first bytes to an `https` address are those of TLS, and there is no second try without it.
#[tokio::test]
async fn https_never_falls_back_to_http() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("https://{}", listener.local_addr().unwrap());
    let heard = tokio::spawn(async move {
        let mut heard = Vec::new();
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut start = [0; 4096];
        let length = stream.read(&mut start).await.unwrap();
        heard.extend_from_slice(&start[..length]);
        drop(stream);
        let second = tokio::time::timeout(Duration::from_millis(300), listener.accept());
        (heard, second.await.is_ok())
    });
    let answer = fetcher(&address).ask(&feeds()).await;
    assert_eq!(answer, Err(ServerError::Fetch(FetchError::Network)));
    let (heard, is_asked_again) = heard.await.unwrap();
    // The start of a TLS handshake.
    assert_eq!(heard[0], 0x16);
    assert!(!is_asked_again);
}

/// Answers each request with the next of these, and then always with the last.
struct InTurn(Mutex<Vec<ResponseTemplate>>);

impl InTurn {
    fn new(answers: impl IntoIterator<Item = ResponseTemplate>) -> InTurn {
        let mut answers: Vec<_> = answers.into_iter().collect();
        answers.reverse();
        InTurn(Mutex::new(answers))
    }
}

impl Respond for InTurn {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        let mut answers = self.0.lock().unwrap();
        match answers.len() {
            1 => answers[0].clone(),
            _ => answers.pop().unwrap(),
        }
    }
}

/// A server that knows only the token `new`, and gives `old` for the first login.
async fn a_reader_with_a_new_token() -> MockServer {
    let server = MockServer::start().await;
    route(
        &server,
        LOGIN,
        InTurn::new([text("LSID=null\nAuth=old"), text("LSID=null\nAuth=new")]),
    )
    .await;
    route(&server, TOKEN, text("token")).await;
    let taken = Mock::given(header("authorization", "GoogleLogin auth=new"));
    taken.respond_with(text("OK")).mount(&server).await;
    // The first sync, before the password changed.
    let before = Mock::given(path(FEEDS)).respond_with(text("feeds"));
    before.up_to_n_times(1).mount(&server).await;
    let refused = Mock::given(any()).respond_with(ResponseTemplate::new(401));
    refused.with_priority(9).mount(&server).await;
    server
}

#[tokio::test]
async fn an_old_token_is_renewed_once() {
    let server = a_reader_with_a_new_token().await;
    let fetcher = fetcher(&server.uri());
    assert_eq!(fetcher.ask(&feeds()).await.as_deref(), Ok("feeds"));
    // It had its login in this sync.
    assert_eq!(fetcher.ask(&edit()).await, Err(UNAUTHORIZED));
    assert_eq!(count(&server, LOGIN).await, 1);

    fetcher.start_sync().await;
    // Two at once need only one login.
    let edit = edit();
    let (first, second) = tokio::join!(fetcher.ask(&edit), fetcher.ask(&edit));
    assert_eq!((first.as_deref(), second.as_deref()), (Ok("OK"), Ok("OK")));
    assert_eq!(count(&server, LOGIN).await, 2);
}

/// Miniflux also answers so to a form that is too long. It is no refused login.
#[tokio::test]
async fn a_new_token_that_is_not_taken_ends_after_one_login_for_each_sync() {
    let server = a_reader().await;
    route(&server, EDIT, ResponseTemplate::new(401)).await;
    let fetcher = fetcher(&server.uri());
    for syncs in 1..4 {
        fetcher.start_sync().await;
        for _ in 0..3 {
            assert_eq!(fetcher.ask(&edit()).await, Err(UNAUTHORIZED));
        }
        assert_eq!(count(&server, LOGIN).await, syncs);
        // One that it does not take holds up no other.
        assert_eq!(fetcher.ask(&feeds()).await.as_deref(), Ok("feeds"));
    }
}

#[tokio::test]
async fn a_refused_login_is_not_repeated() {
    for status in [401, 403] {
        let server = a_reader().await;
        route(&server, LOGIN, ResponseTemplate::new(status)).await;
        let fetcher = fetcher(&server.uri());
        for _ in 0..3 {
            fetcher.start_sync().await;
            assert_eq!(fetcher.ask(&feeds()).await, Err(ServerError::Refused));
            assert_eq!(fetcher.ask(&edit()).await, Err(ServerError::Refused));
        }
        assert_eq!(received(&server).await.len(), 1);
    }
}

/// Whatever the status. The word counts only as the whole line of an answer to the login.
#[tokio::test]
async fn a_refusal_in_words_is_not_repeated() {
    const REFUSAL: &str = "Error=BadAuthentication";
    for status in [200, 400, 404, 500] {
        let server = a_reader().await;
        let refused = ResponseTemplate::new(status).set_body_string(format!("{REFUSAL}\r\n"));
        route(&server, LOGIN, refused).await;
        let fetcher = fetcher(&server.uri());
        for _ in 0..3 {
            fetcher.start_sync().await;
            let answer = fetcher.ask(&feeds()).await;
            assert_eq!(answer, Err(ServerError::Refused), "{status}");
        }
        assert_eq!(received(&server).await.len(), 1);
    }

    for (at, body) in [(LOGIN, "No Error=BadAuthentication?"), (EDIT, REFUSAL)] {
        let server = a_reader().await;
        let failed = ResponseTemplate::new(400).set_body_string(body);
        route(&server, at, failed).await;
        let answer = fetcher(&server.uri()).ask(&edit()).await;
        let is_status = matches!(answer, Err(ServerError::Status { status: 400, .. }));
        assert!(is_status, "{at}: {answer:?}");
    }

    // An article can hold the line too.
    let server = a_reader().await;
    route(&server, FEEDS, text(REFUSAL)).await;
    let answer = fetcher(&server.uri()).ask(&feeds()).await;
    assert_eq!(answer.as_deref(), Ok(REFUSAL));
}

#[tokio::test]
async fn a_failed_login_waits_for_the_next_sync() {
    let server = a_reader().await;
    let failing = InTurn::new([
        ResponseTemplate::new(503).insert_header("retry-after", "120"),
        text(&format!("LSID=null\nAuth={AUTH}")),
    ]);
    route(&server, LOGIN, failing).await;
    let fetcher = fetcher(&server.uri());
    let failed = ServerError::Status {
        status: 503,
        retry_after: Some(Duration::from_secs(120)),
    };
    assert_eq!(fetcher.ask(&feeds()).await, Err(failed.clone()));
    assert_eq!(fetcher.ask(&feeds()).await, Err(failed));
    assert_eq!(count(&server, LOGIN).await, 1);
    fetcher.start_sync().await;
    assert_eq!(fetcher.ask(&feeds()).await.as_deref(), Ok("feeds"));
    assert_eq!(count(&server, LOGIN).await, 2);
}

/// The server may have got it all the same.
#[tokio::test]
async fn a_login_that_was_broken_off_counts_as_a_try() {
    let server = a_reader().await;
    let slow = text("LSID=null\nAuth=a").set_delay(Duration::from_secs(60));
    route(&server, LOGIN, slow).await;
    let fetcher = fetcher(&server.uri());
    let request = feeds();
    let asked = tokio::time::timeout(Duration::from_millis(500), fetcher.ask(&request));
    assert!(asked.await.is_err());
    let timeout = ServerError::Fetch(FetchError::Timeout);
    assert_eq!(fetcher.ask(&feeds()).await, Err(timeout));
    assert_eq!(count(&server, LOGIN).await, 1);
}

#[tokio::test]
async fn a_strange_answer_to_the_login_gives_no_token() {
    let long = format!("LSID=null\nAuth={}", "a".repeat(5_000));
    for (login, token) in [
        ("<html>Welcome</html>", "token"),
        ("", "token"),
        ("SID=a\nLSID=null", "token"),
        ("LSID=null\nAuth=", "token"),
        ("LSID=null\nAuth=a\rX-More: b", "token"),
        (long.as_str(), "token"),
        ("LSID=null\nAuth=a", ""),
        ("LSID=null\nAuth=a", "<html>Not found</html>"),
        ("LSID=null\nAuth=a", "a\nb"),
        ("LSID=null\nAuth=a", &long),
    ] {
        let server = a_reader().await;
        route(&server, LOGIN, text(login)).await;
        route(&server, TOKEN, text(token)).await;
        let answer = fetcher(&server.uri()).ask(&feeds()).await;
        assert_eq!(answer, Err(ServerError::Unreadable), "{login} {token}");
        assert_eq!(count(&server, FEEDS).await, 0);
    }
}

/// It may be a server that we never tried, so it gets the login and nothing more.
#[tokio::test]
async fn an_unknown_kind_is_not_connected() {
    let server = a_reader().await;
    route(&server, LOGIN, text("SID=a\nLSID=b\nAuth=a")).await;
    let fetcher = fetcher(&server.uri());
    assert_eq!(fetcher.log_in().await, Err(ServerError::Unreadable));
    assert_eq!(fetcher.ask(&feeds()).await, Err(ServerError::Unreadable));
    let received = received(&server).await;
    let paths: Vec<_> = received.iter().map(|sent| sent.url.path()).collect();
    assert_eq!(paths, [LOGIN]);
}

#[tokio::test]
async fn a_login_is_used_for_what_follows() {
    for (login, kind) in [
        (include_str!("sync/freshrss/login.txt"), Kind::FreshRss),
        (include_str!("sync/miniflux/login.txt"), Kind::Miniflux),
    ] {
        let server = a_reader().await;
        route(&server, LOGIN, text(login)).await;
        let fetcher = fetcher(&server.uri());
        for _ in 0..2 {
            assert_eq!(fetcher.log_in().await, Ok(kind));
        }
        assert_eq!(fetcher.ask(&feeds()).await.as_deref(), Ok("feeds"));
        assert_eq!(count(&server, LOGIN).await, 1);
    }
}

/// Its IDs would mean other articles. So it gets no request of the other one, also in the middle of a sync.
#[tokio::test]
async fn a_server_of_another_kind_is_asked_nothing() {
    let other = Err(ServerError::OtherKind(Kind::FreshRss));
    let server = a_reader().await;
    let fetcher = fetcher(&server.uri()).of_kind(Kind::Miniflux);
    for _ in 0..2 {
        assert_eq!(fetcher.ask(&edit()).await, other);
    }
    assert_eq!(received(&server).await.len(), 1);

    // It was another one at its first login.
    let server = a_reader_with_a_new_token().await;
    let logins = InTurn::new([
        text("SID=old\nLSID=old\nAuth=old"),
        text("LSID=null\nAuth=new"),
    ]);
    let mock = Mock::given(path(LOGIN)).respond_with(logins);
    mock.with_priority(1).mount(&server).await;
    let fetcher = crate::server::fetcher(&server.uri());
    assert_eq!(fetcher.ask(&feeds()).await.as_deref(), Ok("feeds"));
    fetcher.start_sync().await;
    assert_eq!(fetcher.ask(&edit()).await, other);
    assert_eq!(count(&server, EDIT).await, 1);
}

/// The one of Miniflux begins with the name.
#[tokio::test]
async fn a_token_can_have_any_letters() {
    let server = a_reader().await;
    let known = "José Pérez/000";
    route(
        &server,
        LOGIN,
        text(&format!("SID=x\nLSID=null\nAuth={known}\n")),
    )
    .await;
    route(&server, TOKEN, text(known)).await;
    let answer = fetcher(&server.uri()).ask(&edit()).await;
    assert_eq!(answer.as_deref(), Ok("OK"));
    let received = received(&server).await;
    let sent = received.last().unwrap();
    let auth = format!("GoogleLogin auth={known}");
    assert_eq!(sent.headers["authorization"].as_bytes(), auth.as_bytes());
    assert_eq!(
        form(sent),
        [
            pair("a", "user/-/state/com.google/read"),
            pair("i", "1"),
            pair("T", known)
        ]
    );
}

fn bomb(length: usize) -> ResponseTemplate {
    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(&vec![b'a'; length]).unwrap();
    ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(packed.finish().unwrap())
}

#[tokio::test]
async fn a_bomb_stops_at_the_limit() {
    const LIST: usize = 5_000_000;
    const ARTICLES: usize = 30_000_000;
    let articles = || {
        let asked = items(&[ItemId(1)]).next().unwrap();
        asked.request
    };
    let too_large = Err(ServerError::Fetch(FetchError::TooLarge));
    for (length, request, is_taken) in [
        (LIST, feeds(), true),
        (LIST + 1, feeds(), false),
        (LIST + 1, articles(), true),
        (ARTICLES + 1, articles(), false),
    ] {
        let server = a_reader().await;
        route(&server, request.path, bomb(length)).await;
        let answer = fetcher(&server.uri()).ask(&request).await;
        match is_taken {
            true => assert_eq!(answer.map(|body| body.len()), Ok(length)),
            false => assert_eq!(answer, too_large, "{length}"),
        }
    }
    // Neither needs much.
    for at in [LOGIN, TOKEN] {
        let server = a_reader().await;
        route(&server, at, bomb(100_001)).await;
        assert_eq!(
            fetcher(&server.uri()).ask(&feeds()).await,
            too_large,
            "{at}"
        );
    }
}

/// When each request came.
struct Slow(Arc<Mutex<Vec<Instant>>>);

impl Respond for Slow {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        self.0.lock().unwrap().push(Instant::now());
        text("feeds").set_delay(Duration::from_millis(200))
    }
}

#[tokio::test]
async fn it_asks_one_thing_at_a_time() {
    let server = a_reader().await;
    let times = Arc::default();
    route(&server, FEEDS, Slow(Arc::clone(&times))).await;
    let fetcher = fetcher(&server.uri());
    let feeds = feeds();
    let (first, second) = tokio::join!(fetcher.ask(&feeds), fetcher.ask(&feeds));
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(count(&server, LOGIN).await, 1);
    let times = times.lock().unwrap();
    assert!(times[1] - times[0] >= Duration::from_millis(200));
}

#[tokio::test]
async fn an_error_has_its_status_and_the_wait_that_the_server_asks_for() {
    let server = a_reader().await;
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "60");
    route(&server, FEEDS, busy.set_body_string("no")).await;
    let expected = ServerError::Status {
        status: 429,
        retry_after: Some(Duration::from_secs(60)),
    };
    assert_eq!(fetcher(&server.uri()).ask(&feeds()).await, Err(expected));
}

/// Fails to compile when one of these types gets a `Debug` or `Display`: then two traits fit.
#[test]
fn what_holds_the_login_cannot_be_printed() {
    trait Unprinted<Way> {
        fn check() {}
    }
    struct WithDebug;
    struct WithDisplay;
    impl<T> Unprinted<()> for T {}
    impl<T: Debug> Unprinted<WithDebug> for T {}
    impl<T: Display> Unprinted<WithDisplay> for T {}
    <Account as Unprinted<_>>::check();
    <ServerFetcher as Unprinted<_>>::check();
    <protocol::Request as Unprinted<_>>::check();
    <protocol::Login as Unprinted<_>>::check();
    <protocol::Token as Unprinted<_>>::check();
}

/// See `with_a_proxy`.
#[tokio::test]
async fn proxy_variables_get_no_login() {
    if let Some(target) = proxy_test_target() {
        assert_eq!(fetcher(&target).ask(&feeds()).await.as_deref(), Ok("feeds"));
        return;
    }
    let server = a_reader().await;
    with_a_proxy("server::proxy_variables_get_no_login", &server.uri()).await;
    assert_eq!(received(&server).await.len(), 3);
}

/// The permission for the server is not one for a feed.
#[tokio::test]
async fn the_server_is_no_way_in_for_a_feed() {
    let server = a_reader().await;
    assert!(fetcher(&server.uri()).ask(&feeds()).await.is_ok());
    let request = Request {
        url: url(&server.uri()),
        max_bytes: 10,
        etag: None,
        last_modified: None,
        read: None,
    };
    let feeds = Fetcher::new(Default::default());
    let error = feeds.get(request).await.err();
    assert_eq!(error, Some(FetchError::BlockedAddress));
}
