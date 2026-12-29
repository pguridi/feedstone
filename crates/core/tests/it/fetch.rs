//! Safe fetching: every limit and address rule, tried against a local server.

use std::collections::HashSet;
use std::net::TcpListener;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use feedstone_core::fetch::{FetchError, Fetcher, Request, Response, is_public};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;
use wiremock::matchers::{any, header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROXY_TEST_TARGET: &str = "FEEDSTONE_PROXY_TEST_TARGET";

/// 100,000 zero bytes, compressed with gzip.
const BOMB: &[u8] = b"\
    \x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x13\xed\xc1\x31\x01\x00\x00\x00\xc2\xa0\xf5\x4f\x6d\
    \x0d\x0f\xa0\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
    \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
    \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
    \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
    \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x80\x57\x03\x7d\x95\x11\xd4\xa0\x86\x01\x00";

fn request(url: &str) -> Request {
    Request {
        url: Url::parse(url).unwrap(),
        max_bytes: 10_000,
        etag: None,
        last_modified: None,
        read: None,
    }
}

/// A fetcher that may contact only this host and port on the private network.
fn allowing(host: &str, port: u16) -> Fetcher {
    Fetcher::new(HashSet::from([(host.to_owned(), port)]))
}

fn allowing_server(server: &MockServer) -> Fetcher {
    allowing("127.0.0.1", server.address().port())
}

async fn serving(response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(response)
        .mount(&server)
        .await;
    server
}

async fn route(server: &MockServer, at: &str, response: ResponseTemplate) {
    Mock::given(path(at))
        .respond_with(response)
        .mount(server)
        .await;
}

/// Fetches the only response a new server gives.
async fn fetched(response: ResponseTemplate) -> Response {
    let server = serving(response).await;
    get(&allowing_server(&server), request(&server.uri())).await
}

/// The text we read from a page with this body and content type.
async fn text_of(body: impl Into<Vec<u8>>, mime: &str) -> String {
    let page = ResponseTemplate::new(200).set_body_raw(body.into(), mime);
    fetched(page).await.body
}

async fn get(fetcher: &Fetcher, request: Request) -> Response {
    match fetcher.get(request).await {
        Ok(response) => response,
        Err(error) => panic!("{error:?}"),
    }
}

async fn error_for(fetcher: &Fetcher, url: &str) -> Option<FetchError> {
    fetcher.get(request(url)).await.err()
}

fn redirect_to(location: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", location)
}

#[test]
fn private_and_special_addresses_are_not_public() {
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.255",
        "0.0.0.0",
        "0.1.2.3",
        "192.0.0.1",
        "192.0.2.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::127.0.0.1",
        "fe80::1",
        "fec0::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "64:ff9b::a00:1",
        "64:ff9b:1::a00:1",
        "2001::1",
        "2001:db8::1",
        "2002:a00:1::",
        "3fff::1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip} must be blocked");
    }
}

#[test]
fn internet_addresses_are_public() {
    for ip in [
        "1.1.1.1",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.0.1",
        "172.32.0.1",
        "223.255.255.255",
        "2606:4700::1111",
        "2001:200::1",
        // How a network with only IPv6 reaches 1.1.1.1.
        "64:ff9b::101:101",
    ] {
        assert!(is_public(ip.parse().unwrap()), "{ip} must be allowed");
    }
}

#[tokio::test]
async fn private_addresses_are_blocked_however_they_are_written() {
    let server = serving(ResponseTemplate::new(200)).await;
    let fetcher = allowing_server(&server);
    let port = server.address().port();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let other_port = other.local_addr().unwrap().port();

    for url in [
        format!("http://127.0.0.1:{other_port}/"),
        "http://localhost/".to_owned(),
        format!("http://localhost:{port}/"),
        "http://2130706433/".to_owned(),
        "http://0x7f.1/".to_owned(),
        "http://[::1]/".to_owned(),
        "http://[::ffff:10.0.0.1]/".to_owned(),
    ] {
        assert_eq!(
            error_for(&fetcher, &url).await,
            Some(FetchError::BlockedAddress),
            "{url}"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_host_name_is_allowed_only_with_its_port() {
    let server = serving(ResponseTemplate::new(200)).await;
    let port = server.address().port();
    let other = serving(ResponseTemplate::new(200)).await;
    let fetcher = allowing("localhost", port);

    assert_eq!(
        error_for(&fetcher, &format!("http://localhost:{port}/")).await,
        None
    );
    let url = format!("http://localhost:{}/", other.address().port());
    assert_eq!(
        error_for(&fetcher, &url).await,
        Some(FetchError::BlockedAddress)
    );
}

#[tokio::test]
async fn redirects_are_checked_like_the_first_address() {
    for (location, expected) in [
        ("http://169.254.169.254/", FetchError::BlockedAddress),
        ("http://localhost/", FetchError::BlockedAddress),
        ("file:///etc/passwd", FetchError::BadScheme),
        ("ftp://example.com/", FetchError::BadScheme),
    ] {
        let server = serving(redirect_to(location)).await;
        let error = error_for(&allowing_server(&server), &server.uri()).await;
        assert_eq!(error, Some(expected), "{location}");
    }
}

#[tokio::test]
async fn a_link_that_is_not_http_is_refused() {
    let fetcher = Fetcher::new(HashSet::new());
    assert_eq!(
        error_for(&fetcher, "file:///etc/passwd").await,
        Some(FetchError::BadScheme)
    );
}

#[tokio::test]
async fn five_redirects_are_followed_and_a_sixth_is_not() {
    let server = MockServer::start().await;
    for hop in 0..6 {
        route(
            &server,
            &format!("/{hop}"),
            redirect_to(&format!("/{}", hop + 1)),
        )
        .await;
    }
    route(
        &server,
        "/6",
        ResponseTemplate::new(200).set_body_string("end"),
    )
    .await;
    let fetcher = allowing_server(&server);

    let response = get(&fetcher, request(&format!("{}/1", server.uri()))).await;
    assert_eq!(response.body, "end");
    assert_eq!(response.final_url.path(), "/6");

    let error = error_for(&fetcher, &format!("{}/0", server.uri())).await;
    assert_eq!(error, Some(FetchError::TooManyRedirects));
}

#[tokio::test]
async fn a_redirect_to_nowhere_is_an_error() {
    let server = serving(ResponseTemplate::new(302)).await;
    let error = error_for(&allowing_server(&server), &server.uri()).await;
    assert_eq!(error, Some(FetchError::Status(302)));
}

#[tokio::test]
async fn a_redirect_may_have_accents_but_not_broken_text() {
    let server = MockServer::start().await;
    for (at, location) in [("/ok", "/año-nuevo".as_bytes()), ("/broken", b"/a\xf1o")] {
        let redirect = ResponseTemplate::new(301).insert_header("location", location);
        route(&server, at, redirect).await;
    }
    route(&server, "/a%C3%B1o-nuevo", ResponseTemplate::new(200)).await;
    let fetcher = allowing_server(&server);

    let response = get(&fetcher, request(&format!("{}/ok", server.uri()))).await;
    assert_eq!(response.final_url.path(), "/a%C3%B1o-nuevo");
    let error = error_for(&fetcher, &format!("{}/broken", server.uri())).await;
    assert_eq!(error, Some(FetchError::Status(301)));
}

#[tokio::test]
async fn the_final_address_has_no_password() {
    let server = MockServer::start().await;
    route(&server, "/start", redirect_to("/end")).await;
    route(&server, "/end", ResponseTemplate::new(200)).await;
    let link = format!("http://bob:hunter2@{}/start", server.address());
    let response = get(&allowing_server(&server), request(&link)).await;
    assert_eq!(response.final_url.as_str(), format!("{}/end", server.uri()));
    // The site itself still needs them.
    for sent in server.received_requests().await.unwrap() {
        assert!(sent.headers.contains_key("authorization"));
    }
}

#[tokio::test]
async fn the_size_limit_counts_decompressed_bytes() {
    let bomb = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(BOMB);
    let server = serving(bomb).await;
    let fetcher = allowing_server(&server);

    assert_eq!(
        error_for(&fetcher, &server.uri()).await,
        Some(FetchError::TooLarge)
    );

    let exact = Request {
        max_bytes: 100_000,
        ..request(&server.uri())
    };
    assert_eq!(get(&fetcher, exact).await.body.len(), 100_000);
}

#[tokio::test]
async fn accents_survive_every_way_of_declaring_the_encoding() {
    let cases: [(&str, &[u8]); 9] = [
        ("text/html; charset=windows-1252", b"A\xf1o"),
        ("text/html; Charset=\"ISO-8859-1\"", b"A\xf1o"),
        ("text/html", b"<meta charset=\"windows-1252\">A\xf1o"),
        (
            "text/html",
            b"<META http-equiv=Content-Type content='text/html; charset=iso-8859-1'>A\xf1o",
        ),
        (
            "application/rss+xml",
            b"<?xml version='1.0' encoding='ISO-8859-1'?>A\xf1o",
        ),
        // The header wins over the page.
        (
            "text/html; charset=utf-8",
            b"<meta charset=\"windows-1252\">A\xc3\xb1o",
        ),
        // Nothing declared.
        ("text/html", b"A\xf1o"),
        ("text/html", b"A\xc3\xb1o"),
        // A byte order mark.
        ("text/html", b"\xff\xfeA\x00\xf1\x00o\x00"),
    ];
    for (mime, body) in cases {
        let text = text_of(body, mime).await;
        assert!(text.ends_with("Año"), "{mime}: {text}");
    }
}

/// Bytes that are valid in both encodings, so only the declaration can tell them apart.
#[tokio::test]
async fn a_declaration_is_obeyed_only_where_it_belongs() {
    for (mime, declaration) in [
        ("text/html", "<meta charset=\"windows-1252\">"),
        ("text/html", "<meta\nname=x charset = windows-1252 />"),
        ("text/html", "<!-- a > b --><meta charset=windows-1252>"),
        ("text/html", "<!--><meta charset=windows-1252>"),
        (
            "text/html",
            "<meta content=\"text/html; charset=windows-1252\" http-equiv=\"Content-Type\">",
        ),
        (
            "text/xml",
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>",
        ),
        (
            "text/html",
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>",
        ),
    ] {
        let body = format!("{declaration}ñ");
        let text = text_of(body, mime).await;
        assert!(text.ends_with("Ã±"), "{declaration}");
    }

    let late = format!("{}<meta charset=\"windows-1252\">", " ".repeat(1024));
    for (mime, text) in [
        ("text/html", late.as_str()),
        (
            "text/html",
            "<meta name=\"description\" content=\"charset\"><p>charset=windows-1252 ",
        ),
        (
            "text/html",
            "<meta name=\"description\" content=\"Use charset=windows-1252\">",
        ),
        ("text/html", "<!-- <meta charset=\"windows-1252\"> -->"),
        (
            "text/html",
            "<!-- never closed <meta charset=\"windows-1252\">",
        ),
        (
            "text/html",
            "<meta http-equiv=refresh content=\"0; url=/?charset=windows-1252\">",
        ),
        ("text/html", "<meta data-charset=\"windows-1252\">"),
        ("text/html", "<metadata charset=\"windows-1252\">"),
        ("text/html", "<img alt='<meta charset=\"windows-1252\">'>"),
        ("text/html", "<meta charset=\"utf-16\">"),
        (
            "application/rss+xml",
            "<rss><![CDATA[<meta charset=\"windows-1252\">]]></rss>",
        ),
    ] {
        let body = format!("{text}ñ");
        let text = text_of(body.clone(), mime).await;
        assert_eq!(text, body);
    }
}

#[tokio::test]
async fn a_stray_byte_does_not_garble_undeclared_text() {
    let broken = b"A\xc3\xb1o y coraz\xc3\xb3n \xc3";
    let text = text_of(broken, "text/html").await;
    assert_eq!(text, "Año y corazón \u{fffd}");

    // XML and JSON are UTF-8 unless they say otherwise, so there is nothing to guess.
    for mime in [
        "application/xml",
        "application/atom+xml",
        "application/feed+json",
    ] {
        let text = text_of(b"A\xf1o", mime).await;
        assert_eq!(text, "A\u{fffd}o", "{mime}");
    }
    // The start of the text decides only when the content type does not.
    let xml = b"<?xml version=\"1.0\"?>A\xf1o";
    for (mime, expected) in [
        ("application/xml", "A\u{fffd}o"),
        ("", "A\u{fffd}o"),
        ("text/html", "A\u{f1}o"),
    ] {
        let text = text_of(xml, mime).await;
        assert!(text.ends_with(expected), "{mime}: {text}");
    }

    // Mostly plain text with a few accents is still Windows-1252.
    let old = [b"x".repeat(5000).as_slice(), b" a\xf1o coraz\xf3n"].concat();
    let text = text_of(old, "text/html").await;
    assert!(text.ends_with(" año corazón"));
}

/// Older XHTML pages start like XML, but name their encoding only in a `meta` tag.
#[tokio::test]
async fn an_xhtml_page_keeps_its_accents() {
    for meta in [
        "<meta charset=windows-1252>",
        "<meta http-equiv='Content-Type' content='text/html; charset=windows-1252' />",
    ] {
        for mime in ["text/html", ""] {
            let body = [b"<?xml version=\"1.0\"?>", meta.as_bytes(), b"A\xf1o"].concat();
            let text = text_of(body, mime).await;
            assert!(text.ends_with("Año"), "{mime}: {text}");
        }
    }
    // The XML declaration comes first when both name one.
    let both = "<?xml version='1.0' encoding='windows-1252'?><meta charset=utf-8>ñ";
    assert!(text_of(both, "text/html").await.ends_with("Ã±"));
}

#[tokio::test]
async fn only_text_that_is_still_compressed_is_refused() {
    let encoded = |encoding: &str| {
        ResponseTemplate::new(200)
            .insert_header("content-encoding", encoding)
            .set_body_string("Año")
    };
    for encoding in [
        "br",
        "gzip, br",
        "utf-8, BR",
        "GZIP",
        "x-gzip",
        "Deflate",
        "zstd",
        "compress",
    ] {
        let server = serving(encoded(encoding)).await;
        let error = error_for(&allowing_server(&server), &server.uri()).await;
        assert_eq!(error, Some(FetchError::Network), "{encoding}");
    }
    for harmless in ["identity", "Identity", "utf-8", "none", "aws-chunked", ""] {
        let server = serving(encoded(harmless)).await;
        let response = allowing_server(&server).get(request(&server.uri())).await;
        let body = response.map(|response| response.body);
        assert_eq!(body.as_deref(), Ok("Año"), "{harmless}");
    }
}

#[tokio::test]
async fn unchanged_content_returns_304() {
    let server = MockServer::start().await;
    // Matched as raw text: wiremock's `header` splits values at commas.
    Mock::given(header("if-none-match", "\"v1\""))
        .and(|sent: &wiremock::Request| {
            sent.headers["if-modified-since"] == "Sun, 27 Dec 2026 10:00:00 GMT"
        })
        .respond_with(ResponseTemplate::new(304))
        .mount(&server)
        .await;
    let conditional = Request {
        etag: Some("\"v1\"".to_owned()),
        last_modified: Some("Sun, 27 Dec 2026 10:00:00 GMT".to_owned()),
        ..request(&server.uri())
    };
    assert_eq!(
        get(&allowing_server(&server), conditional).await.status,
        304
    );
}

/// Another site must not learn them, and could answer "unchanged" about a page we never saw.
#[tokio::test]
async fn validators_go_only_to_the_site_that_was_asked() {
    let new_site = serving(ResponseTemplate::new(200).set_body_string("new")).await;
    let old_site = MockServer::start().await;
    route(&old_site, "/feed", redirect_to("/moved")).await;
    route(&old_site, "/moved", redirect_to(&new_site.uri())).await;
    let ports = [&old_site, &new_site].map(|site| ("127.0.0.1".to_owned(), site.address().port()));
    let conditional = Request {
        etag: Some("\"v1\"".to_owned()),
        last_modified: Some("Sun, 27 Dec 2026 10:00:00 GMT".to_owned()),
        ..request(&format!("{}/feed", old_site.uri()))
    };
    let response = get(&Fetcher::new(HashSet::from(ports)), conditional).await;
    assert_eq!(response.body, "new");

    for (site, count, expected) in [(&old_site, 2, true), (&new_site, 1, false)] {
        let requests = site.received_requests().await.unwrap();
        assert_eq!(requests.len(), count);
        for sent in requests {
            assert_eq!(sent.headers.contains_key("if-none-match"), expected);
            assert_eq!(sent.headers.contains_key("if-modified-since"), expected);
        }
    }
}

#[tokio::test]
async fn validators_are_returned_for_the_next_request() {
    let response = fetched(
        ResponseTemplate::new(200)
            .insert_header("etag", "W/\"v2\"")
            .insert_header("last-modified", "Sun, 27 Dec 2026 10:00:00 GMT"),
    )
    .await;
    assert_eq!(response.etag.as_deref(), Some("W/\"v2\""));
    assert_eq!(
        response.last_modified.as_deref(),
        Some("Sun, 27 Dec 2026 10:00:00 GMT")
    );
    assert_eq!(response.retry_after, None);
}

#[tokio::test]
async fn a_failure_keeps_its_status_and_wait_but_not_its_page() {
    let response = fetched(
        ResponseTemplate::new(429)
            .insert_header("retry-after", "120")
            .set_body_string("Are you a robot?"),
    )
    .await;
    assert_eq!(response.status, 429);
    assert_eq!(response.retry_after, Some(Duration::from_secs(120)));
    assert_eq!(response.body, "");
}

#[tokio::test]
async fn retry_after_can_be_a_date_and_ignores_nonsense() {
    let wait = async |value: &str| {
        fetched(ResponseTemplate::new(503).insert_header("retry-after", value))
            .await
            .retry_after
    };
    assert_eq!(
        wait("Sun, 06 Nov 1994 08:49:37 GMT").await,
        Some(Duration::ZERO)
    );
    assert!(wait("Fri, 31 Dec 2100 23:59:59 GMT").await > Some(Duration::from_secs(1_000_000)));
    // Too long to count, which is still a wait.
    for forever in [
        "99999999999",
        "99999999999999999999",
        "Fri, 31 Dec 9999 23:59:59 GMT",
    ] {
        assert!(
            wait(forever).await > Some(Duration::from_secs(1_000_000)),
            "{forever}"
        );
    }
    for nonsense in ["soon", "-5", "", "31 Dec 9999"] {
        assert_eq!(wait(nonsense).await, None, "{nonsense}");
    }
}

#[tokio::test]
async fn requests_say_nothing_about_the_user() {
    let server = MockServer::start().await;
    route(
        &server,
        "/start",
        redirect_to("/end").insert_header("set-cookie", "id=1; Path=/"),
    )
    .await;
    route(&server, "/end", ResponseTemplate::new(200)).await;
    get(
        &allowing_server(&server),
        request(&format!("{}/start", server.uri())),
    )
    .await;

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    for sent in requests {
        assert!(!sent.headers.contains_key("cookie"));
        assert!(!sent.headers.contains_key("referer"));
        assert_eq!(sent.headers["user-agent"], "feedstone/0.1");
    }
}

/// A proxy would connect for us and skip the address checks. The variables are read from the
/// environment, so this test runs itself again in a child process that has them set.
#[tokio::test]
async fn proxy_variables_are_ignored() {
    if let Ok(target) = std::env::var(PROXY_TEST_TARGET) {
        let port = Url::parse(&target).unwrap().port().unwrap();
        assert_eq!(error_for(&allowing("127.0.0.1", port), &target).await, None);
        let blocked = error_for(&Fetcher::new(HashSet::new()), "http://localhost/").await;
        assert_eq!(blocked, Some(FetchError::BlockedAddress));
        return;
    }

    let server = serving(ResponseTemplate::new(200)).await;
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", "fetch::proxy_variables_are_ignored"])
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .env(PROXY_TEST_TARGET, server.uri())
        .env("http_proxy", &proxy_url)
        .env("all_proxy", &proxy_url);
    let output = tokio::task::spawn_blocking(move || child.output())
        .await
        .unwrap()
        .unwrap();

    let connection = proxy.accept().map_err(|error| error.kind());
    assert_eq!(
        connection.err(),
        Some(std::io::ErrorKind::WouldBlock),
        "the proxy was contacted"
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn bytes_arrive_unchanged() {
    let body: Vec<u8> = (0..=255).collect();
    let page = ResponseTemplate::new(200).set_body_raw(body.clone(), "text/html; charset=latin1");
    let server = serving(page).await;
    let fetcher = allowing_server(&server);
    let response = fetcher.get_bytes(request(&server.uri())).await;
    assert!(response.is_ok_and(|response| response.body == body));
}

#[tokio::test]
async fn bytes_have_the_same_limits_as_text() {
    let server = MockServer::start().await;
    let big = ResponseTemplate::new(200).set_body_bytes(vec![0; 10_001]);
    route(&server, "/big", big).await;
    let bomb = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(BOMB);
    route(&server, "/bomb", bomb).await;
    route(&server, "/private", redirect_to("http://192.168.1.1/")).await;
    route(&server, "/file", redirect_to("file:///etc/passwd")).await;
    route(&server, "/loop", redirect_to("/loop")).await;

    let fetcher = allowing_server(&server);
    for (url, expected) in [
        (format!("{}/big", server.uri()), FetchError::TooLarge),
        (format!("{}/bomb", server.uri()), FetchError::TooLarge),
        (
            format!("{}/private", server.uri()),
            FetchError::BlockedAddress,
        ),
        (format!("{}/file", server.uri()), FetchError::BadScheme),
        (
            format!("{}/loop", server.uri()),
            FetchError::TooManyRedirects,
        ),
        ("http://localhost/".to_owned(), FetchError::BlockedAddress),
        ("http://[::1]/".to_owned(), FetchError::BlockedAddress),
    ] {
        let error = fetcher.get_bytes(request(&url)).await.err();
        assert_eq!(error, Some(expected), "{url}");
    }
}

#[tokio::test]
async fn cookies_and_the_referring_page_are_never_sent() {
    let server = MockServer::start().await;
    let first = redirect_to("/second").insert_header("set-cookie", "id=1; Path=/");
    route(&server, "/first", first).await;
    route(&server, "/second", ResponseTemplate::new(200)).await;
    let fetcher = allowing_server(&server);
    for _ in 0..2 {
        let first = request(&format!("{}/first", server.uri()));
        assert!(fetcher.get_bytes(first).await.is_ok());
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 4);
    for request in requests {
        assert!(!request.headers.contains_key("cookie"));
        assert!(!request.headers.contains_key("referer"));
    }
}

#[tokio::test]
async fn a_fetcher_for_https_refuses_http_also_after_a_redirect() {
    let server = serving(redirect_to("http://1.1.1.1/file")).await;
    let fetcher = allowing_server(&server).https_only(Duration::from_secs(5));
    for url in ["http://1.1.1.1/", &server.uri()] {
        let error = error_for(&fetcher, url).await;
        assert_eq!(error, Some(FetchError::BadScheme), "{url}");
    }
}

#[tokio::test]
async fn a_fetcher_for_https_has_its_own_time_limit() {
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(5));
    let server = serving(slow).await;
    let fetcher = allowing_server(&server).https_only(Duration::from_millis(100));
    let error = error_for(&fetcher, &server.uri()).await;
    assert_eq!(error, Some(FetchError::Timeout));
}

/// The rest comes within a limit of its own, but not within that of the whole.
#[tokio::test]
async fn the_time_limit_covers_the_beginning_and_the_rest_together() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let limit = Duration::from_secs(1);
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = stream.read(&mut [0; 1024]).await;
        tokio::time::sleep(limit * 6 / 10).await;
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\na")
            .await;
        tokio::time::sleep(limit * 7 / 10).await;
        let _ = stream.write_all(b"b").await;
    });
    let fetcher = allowing("127.0.0.1", port).https_only(limit);
    let error = error_for(&fetcher, &format!("http://127.0.0.1:{port}/")).await;
    assert_eq!(error, Some(FetchError::Timeout));
}

/// The tests of the app use this as an app without a network.
#[tokio::test]
async fn without_any_time_nobody_is_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let fetcher = allowing("127.0.0.1", port).https_only(Duration::ZERO);
    let error = error_for(&fetcher, &format!("http://127.0.0.1:{port}/")).await;
    assert_eq!(error, Some(FetchError::Timeout));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(listener.accept().is_err(), "it connected");
}

#[tokio::test]
async fn a_private_address_gives_the_host_and_port_that_would_be_asked() {
    let fetcher = Fetcher::new(HashSet::new());
    for (link, expected) in [
        ("http://127.0.0.1:8080/feed", Some(("127.0.0.1", 8080))),
        (
            "https://user:secret@192.168.1.2/feed",
            Some(("192.168.1.2", 443)),
        ),
        ("http://[::1]:8080/", Some(("[::1]", 8080))),
        ("http://localhost/", Some(("localhost", 80))),
        // Other spellings of the same address.
        ("http://2130706433/", Some(("127.0.0.1", 80))),
        ("http://1.1.1.1/", None),
        ("http://[2606:4700::1111]/", None),
        ("file:///etc/passwd", None),
        ("ftp://127.0.0.1/", None),
        ("http://nothing.invalid/", None),
    ] {
        let found = fetcher.private_host(&link.parse().unwrap()).await;
        let expected = expected.map(|(host, port)| (host.to_owned(), port));
        assert_eq!(found, expected, "{link}");
    }
}

/// Answers one request with these pieces, each as a chunk of its own, and then stays silent without
/// closing the connection. `length` is what it says about the whole page.
async fn silent_after(pieces: &[&'static [u8]], length: Option<usize>) -> (Fetcher, Url) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let pieces = pieces.to_vec();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).await;
        let how = match length {
            Some(length) => format!("content-length: {length}"),
            None => "transfer-encoding: chunked".to_owned(),
        };
        let start = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\n{how}\r\n\r\n");
        stream.write_all(start.as_bytes()).await.unwrap();
        for piece in pieces {
            let piece = match length {
                Some(_) => piece.to_vec(),
                None => [format!("{:x}\r\n", piece.len()).as_bytes(), piece, b"\r\n"].concat(),
            };
            stream.write_all(&piece).await.unwrap();
            stream.flush().await.unwrap();
        }
        std::future::pending::<()>().await;
    });
    let url = format!("http://127.0.0.1:{port}/").parse().unwrap();
    (allowing("127.0.0.1", port), url)
}

async fn head_of(fetcher: &Fetcher, url: &str, max_bytes: usize) -> Response {
    let request = Request {
        max_bytes,
        ..request(url)
    };
    match fetcher.get_head(request).await {
        Ok(response) => response,
        Err(error) => panic!("{error:?}"),
    }
}

/// The server never sends the rest, so waiting for it would end in a timeout.
#[tokio::test]
async fn only_the_head_of_a_large_page_is_loaded() {
    let head = b"<html><head><title>Pier</title></head><body>The rest";
    let (fetcher, url) = silent_after(&[head], Some(5_000_000)).await;
    let response = head_of(&fetcher, url.as_str(), 512 * 1024).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, "<html><head><title>Pier</title></head>");
}

#[tokio::test]
async fn the_end_of_the_head_is_found_across_chunks_and_in_any_case() {
    let cases: [&[&[u8]]; 5] = [
        &[b"<HEAD>a</HE", b"AD><body>"],
        &[b"<HEAD>a<", b"/", b"h", b"E", b"aD", b">"],
        &[b"<HEAD>a</head", b">", b"b"],
        &[b"<HEAD>a</head\n", b">"],
        &[b"<HEAD>a</he", b"</head>b"],
    ];
    for pieces in cases {
        let (fetcher, url) = silent_after(pieces, None).await;
        let body = head_of(&fetcher, url.as_str(), 10_000).await.body;
        assert!(body.starts_with("<HEAD>a</"), "{body}");
        let end = body.to_ascii_lowercase();
        assert!(
            end.trim_end().trim_end_matches('>').ends_with("</head"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn a_page_without_the_end_of_a_head_is_loaded_up_to_the_limit() {
    let page = "<header>a</header><p>ñ".repeat(100);
    let server = serving(ResponseTemplate::new(200).set_body_raw(page.clone(), "text/html")).await;
    let fetcher = allowing_server(&server);
    assert_eq!(head_of(&fetcher, &server.uri(), 10_000).await.body, page);
    let cut = head_of(&fetcher, &server.uri(), 1_000).await.body;
    // A letter may be cut in two.
    let whole = cut.trim_end_matches('\u{fffd}');
    assert!(page.starts_with(whole) && whole.len() >= 999, "{cut}");
    // Nothing more is awaited once the limit is reached.
    let (fetcher, url) = silent_after(&[b"0123456789"], None).await;
    assert_eq!(head_of(&fetcher, url.as_str(), 10).await.body, "0123456789");
}

#[tokio::test]
async fn a_head_has_at_most_512_kb_whatever_is_asked() {
    let page = ResponseTemplate::new(200).set_body_raw(vec![b'a'; 1_000_000], "text/html");
    let server = serving(page).await;
    let body = head_of(&allowing_server(&server), &server.uri(), 1_000_000)
        .await
        .body;
    assert_eq!(body.len(), 512 * 1024);
}

#[tokio::test]
async fn a_head_that_grows_when_unpacked_stops_at_the_limit() {
    let bomb = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(BOMB);
    let server = serving(bomb).await;
    let body = head_of(&allowing_server(&server), &server.uri(), 10_000)
        .await
        .body;
    assert_eq!(body.len(), 10_000);
}

#[tokio::test]
async fn a_head_is_unpacked_and_an_error_page_has_none() {
    // `<head><title>A</title></head><p>B`, compressed with gzip.
    const PACKED: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x13, 0xb3, 0xc9, 0x48, 0x4d, 0x4c,
        0xb1, 0xb3, 0x29, 0xc9, 0x2c, 0xc9, 0x49, 0xb5, 0x73, 0xb4, 0xd1, 0x87, 0x30, 0x6c, 0xf4,
        0x21, 0xc2, 0x05, 0x76, 0x4e, 0x00, 0x32, 0x14, 0x3c, 0x50, 0x21, 0x00, 0x00, 0x00,
    ];
    let packed = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(PACKED);
    let server = serving(packed).await;
    let body = head_of(&allowing_server(&server), &server.uri(), 10_000)
        .await
        .body;
    assert_eq!(body, "<head><title>A</title></head>");

    let server = serving(ResponseTemplate::new(404).set_body_string("<head></head>")).await;
    let response = head_of(&allowing_server(&server), &server.uri(), 10_000).await;
    assert_eq!((response.status, response.body.as_str()), (404, ""));
}

#[tokio::test]
async fn a_head_is_never_fetched_from_the_network_at_home() {
    let other = serving(ResponseTemplate::new(200)).await;
    for location in [other.uri(), "http://169.254.169.254/latest/".to_owned()] {
        let server = serving(redirect_to(&location)).await;
        let answer = allowing_server(&server)
            .get_head(request(&server.uri()))
            .await;
        assert_eq!(answer.err(), Some(FetchError::BlockedAddress), "{location}");
    }
    assert!(other.received_requests().await.unwrap().is_empty());
}

/// Fetches with at most 100 bytes, and gives the error and how many bytes were counted.
async fn counted(fetcher: &Fetcher, url: &Url) -> (Option<FetchError>, u64) {
    let read = Arc::new(AtomicU64::new(0));
    let request = Request {
        max_bytes: 100,
        read: Some(read.clone()),
        ..request(url.as_str())
    };
    let error = fetcher.get_bytes(request).await.err();
    (error, read.load(Ordering::SeqCst))
}

#[tokio::test]
async fn what_was_read_is_counted_also_after_a_failure() {
    let (fetcher, url) = silent_after(&[b"0123456789"], Some(10)).await;
    assert_eq!(counted(&fetcher, &url).await, (None, 10));
    // It says that it is large, and nothing of it is read.
    let (fetcher, url) = silent_after(&[b"0123456789"], Some(101)).await;
    let announced = (Some(FetchError::TooLarge), 0);
    assert_eq!(counted(&fetcher, &url).await, announced);
    // It sends more than it may, without a word.
    let (fetcher, url) = silent_after(&[&[b'a'; 60], &[b'b'; 60]], None).await;
    let (error, read) = counted(&fetcher, &url).await;
    assert_eq!((error, read), (Some(FetchError::TooLarge), 120));
}

#[tokio::test]
async fn what_was_read_is_counted_when_the_time_is_up() {
    let (fetcher, url) = silent_after(&[b"0123456789"], Some(50)).await;
    let read = Arc::new(AtomicU64::new(0));
    let request = Request {
        read: Some(read.clone()),
        ..request(url.as_str())
    };
    let asking = tokio::spawn(async move { fetcher.get_bytes(request).await.is_ok() });
    while read.load(Ordering::SeqCst) < 10 && !asking.is_finished() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    asking.abort();
    assert_eq!(read.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn what_is_unpacked_counts_and_not_what_was_sent() {
    let bomb = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .set_body_bytes(BOMB);
    let server = serving(bomb).await;
    let url = server.uri().parse().unwrap();
    let (error, read) = counted(&allowing_server(&server), &url).await;
    assert_eq!(error, Some(FetchError::TooLarge));
    assert!(read > BOMB.len() as u64, "{read}");
}
