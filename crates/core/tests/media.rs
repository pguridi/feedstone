//! Media files are read in parts, from servers that may lie about each of them.

use std::collections::HashSet;
use std::future::ready;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feedstone_core::fetch::{FetchError, Fetcher, PartRequest};
use feedstone_core::media::{Item, Key, Media, MediaError, Part};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{any, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// What is asked from a server at a time.
const CHUNK: usize = 512 * 1024;
const MB: usize = 1024 * 1024;

/// An MP3 as far as anybody looks, in which no two places are alike.
fn sound(length: usize) -> Vec<u8> {
    let mut bytes: Vec<_> = (0..length as u32)
        .map(|n| (n.wrapping_mul(0x9e37_79b1) >> 24) as u8)
        .collect();
    let start = b"ID3\x04\x00\x00\x00\x00\x00\x00";
    let fits = length.min(start.len());
    bytes[..fits].copy_from_slice(&start[..fits]);
    bytes
}

/// The same up to the type, and nothing else.
fn other_sound(length: usize) -> Vec<u8> {
    [&sound(10)[..], &vec![0xaa; length - 10]].concat()
}

/// A file on an honest server. The test can put another one in its place.
#[derive(Clone)]
struct File(Arc<Mutex<Content>>);

struct Content {
    bytes: Vec<u8>,
    etag: Option<&'static str>,
    served: usize,
}

impl File {
    fn new(bytes: Vec<u8>, etag: Option<&'static str>) -> File {
        File(Arc::new(Mutex::new(Content {
            bytes,
            etag,
            served: 0,
        })))
    }

    fn replace(&self, bytes: Vec<u8>, etag: Option<&'static str>) {
        let mut content = self.0.lock().unwrap();
        content.bytes = bytes;
        content.etag = etag;
    }

    /// Waits until this many requests were answered, also those that no read waits for.
    async fn served(&self, times: usize) {
        until(|| self.0.lock().unwrap().served >= times).await;
        assert_eq!(self.0.lock().unwrap().served, times);
    }
}

impl Respond for File {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut content = self.0.lock().unwrap();
        content.served += 1;
        let total = content.bytes.len();
        let etag = content.etag.unwrap_or_default();
        let is_other = header(request, "if-range").is_some_and(|known| known != etag);
        let asked = header(request, "range").filter(|_| !is_other);
        let Some((start, end)) = asked.as_deref().map(range) else {
            return ResponseTemplate::new(200).set_body_bytes(content.bytes.clone());
        };
        if start >= total {
            let all = format!("bytes */{total}");
            return ResponseTemplate::new(416).insert_header("content-range", all);
        }
        let end = end.min(total - 1);
        let answer = ResponseTemplate::new(206)
            .insert_header("content-range", format!("bytes {start}-{end}/{total}"))
            .set_body_raw(&content.bytes[start..=end], "text/html");
        match content.etag {
            Some(etag) => answer.insert_header("etag", etag),
            None => answer,
        }
    }
}

fn header(request: &Request, name: &str) -> Option<String> {
    let value = request.headers.get(name)?;
    Some(value.to_str().unwrap().to_owned())
}

fn range(value: &str) -> (usize, usize) {
    let (start, end) = value
        .strip_prefix("bytes=")
        .and_then(|range| range.split_once('-'))
        .unwrap();
    (start.parse().unwrap(), end.parse().unwrap())
}

/// Waits for what happens beside the test. The limit is only for a test that fails.
async fn until(mut is_so: impl FnMut() -> bool) {
    for _ in 0..6_000 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("it never happened");
}

fn redirect_to(place: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", place)
}

async fn route(server: &MockServer, at: &str, answer: impl Respond + 'static) {
    let route = Mock::given(path(at)).respond_with(answer);
    route.mount(server).await;
}

async fn serving(answer: impl Respond + 'static) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(answer).mount(&server).await;
    server
}

/// The paths that were asked, in order.
async fn asked(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    let paths = requests.iter().map(|request| request.url.path().to_owned());
    paths.collect()
}

fn place(url: &Url) -> (String, u16) {
    (url.host_str().unwrap().to_owned(), url.port().unwrap())
}

fn allowing(url: &Url) -> Fetcher {
    Fetcher::new(HashSet::from([place(url)]))
}

fn key(hash: u32) -> Key {
    Key {
        article: Uuid::nil(),
        item: Item::Episode,
        hash,
    }
}

/// With the file at this address open.
fn opened(url: &Url) -> (Media, Key) {
    let media = Media::new(Arc::new(allowing(url)));
    media.open(key(1), url.clone(), None);
    (media, key(1))
}

fn address(server: &MockServer) -> Url {
    server.uri().parse().unwrap()
}

/// What the first read of a file gives.
async fn first_read(url: &Url) -> Result<Part, MediaError> {
    let (media, key) = opened(url);
    let read = media.read(&key, 0, Some(9)).await;
    assert_eq!(media.problem(&key), read.as_ref().err().copied());
    read
}

/// What a server of our own does after its answer.
#[derive(Clone, Copy)]
enum Then {
    Close,
    /// Sends nothing more, and keeps the connection.
    Hang,
    /// Sends one byte a second.
    Drip,
}

/// A server that can say what no honest one does. `answer` gets the number of the request and its
/// text.
async fn raw(answer: impl Fn(usize, &str) -> (Vec<u8>, Then) + Send + Sync + 'static) -> Url {
    raw_later(move |number, request| ready(answer(number, &request))).await
}

/// The same for an answer that takes a while.
async fn raw_later<F>(answer: impl Fn(usize, String) -> F + Send + Sync + 'static) -> Url
where
    F: Future<Output = (Vec<u8>, Then)> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let answer = Arc::new(answer);
    let requests = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (answer, requests) = (answer.clone(), requests.clone());
            tokio::spawn(async move {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = stream.read_u8().await else {
                        return;
                    };
                    request.push(byte);
                }
                let number = requests.fetch_add(1, Ordering::SeqCst);
                let (bytes, then) = answer(number, String::from_utf8(request).unwrap()).await;
                let _ = stream.write_all(&bytes).await;
                match then {
                    Then::Close => {}
                    Then::Hang => std::future::pending().await,
                    Then::Drip => {
                        while stream.write_all(b"a").await.is_ok() {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                }
            });
        }
    });
    url.parse().unwrap()
}

/// An answer with these headers, each with its line end.
fn answer(status: u16, headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!("HTTP/1.1 {status} Any\r\nConnection: close\r\n{headers}\r\n");
    [head.as_bytes(), body].concat()
}

#[tokio::test]
async fn a_range_is_answered_whole() {
    let bytes = sound(3 * MB + 123);
    let total = bytes.len();
    let server = serving(File::new(bytes.clone(), Some("\"1\""))).await;
    let (media, key) = opened(&address(&server));
    let last = total - 1;
    for (start, end, expected) in [
        // Also when the first read is far from the start, and where parts meet.
        (total - 10, None, last),
        (0, Some(last), last),
        (0, Some(0), 0),
        (CHUNK - 1, Some(CHUNK), CHUNK),
        (CHUNK, Some(2 * CHUNK - 1), 2 * CHUNK - 1),
        (700_000, Some(1_400_000), 1_400_000),
        // Without an end it is cut.
        (5, None, 5 + MB - 1),
        (2 * MB, Some(usize::MAX), last),
    ] {
        let part = media
            .read(&key, start as u64, end.map(|end| end as u64))
            .await
            .unwrap();
        assert!(part.bytes == bytes[start..=expected], "{start}-{end:?}");
        assert_eq!((part.start, part.total), (start as u64, total as u64));
        assert_eq!(part.mime, "audio/mpeg");
    }
    let total = total as u64;
    for (start, end) in [(total, None), (u64::MAX, Some(u64::MAX)), (9, Some(8))] {
        let read = media.read(&key, start, end).await;
        assert_eq!(read.err(), Some(MediaError::OutOfRange), "{start}-{end:?}");
    }
}

#[tokio::test]
async fn small_ranges_ask_the_server_once() {
    let bytes = sound(4 * CHUNK);
    let file = File::new(bytes.clone(), None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    for n in 0..40 {
        let (start, end) = (n * 12_000, (n + 1) * 12_000 - 1);
        let part = media.read(&key, start as u64, Some(end as u64)).await;
        assert!(part.unwrap().bytes == bytes[start..=end]);
    }
    file.served(2).await;
    // What was read ahead is there, and only now the next one is asked.
    media
        .read(&key, CHUNK as u64, Some(CHUNK as u64))
        .await
        .unwrap();
    file.served(3).await;
    let requests = server.received_requests().await.unwrap();
    let ranges: Vec<_> = requests.iter().map(|one| header(one, "range")).collect();
    let expected = [0, 1, 2].map(|n| Some(format!("bytes={}-{}", n * CHUNK, (n + 1) * CHUNK - 1)));
    assert_eq!(ranges, expected);
}

#[tokio::test]
async fn the_least_used_part_goes_first() {
    let file = File::new(sound(34 * CHUNK), None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    let read = async |n: usize| {
        let at = (n * CHUNK) as u64;
        media.read(&key, at, Some(at)).await.unwrap();
    };
    for n in 0..34 {
        read(n).await;
        read(0).await;
    }
    file.served(34).await;
    // 32 stay: the first one, which was used all the time, and the last 31.
    read(0).await;
    read(3).await;
    file.served(34).await;
    read(1).await;
    file.served(35).await;
}

#[tokio::test]
async fn after_redirects_only_the_last_address_is_asked() {
    let server = MockServer::start().await;
    let file = File::new(sound(4 * CHUNK), Some("\"1\""));
    route(&server, "/episode", redirect_to("/counter")).await;
    route(&server, "/counter", redirect_to("/file")).await;
    route(&server, "/file", file.clone()).await;
    let (media, key) = opened(&address(&server).join("/episode").unwrap());
    media
        .read(&key, 0, Some(4 * CHUNK as u64 - 1))
        .await
        .unwrap();
    assert_eq!(
        asked(&server).await,
        ["/episode", "/counter", "/file", "/file", "/file", "/file"]
    );
}

#[tokio::test]
async fn an_address_that_has_expired_is_looked_up_again() {
    for status in [403, 404, 410] {
        let server = MockServer::start().await;
        let bytes = sound(2 * CHUNK);
        let file = File::new(bytes.clone(), Some("\"1\""));
        let lookups = AtomicUsize::new(0);
        let look_up = move |_: &Request| {
            let place = ["/old", "/new"][lookups.fetch_add(1, Ordering::Relaxed)];
            redirect_to(place)
        };
        route(&server, "/episode", look_up).await;
        route(&server, "/new", file.clone()).await;
        let is_first = AtomicUsize::new(0);
        let old = move |request: &Request| match is_first.fetch_add(1, Ordering::Relaxed) {
            0 => file.respond(request),
            _ => ResponseTemplate::new(status),
        };
        route(&server, "/old", old).await;
        let (media, key) = opened(&address(&server).join("/episode").unwrap());
        let part = media.read(&key, 0, Some(2 * CHUNK as u64 - 1)).await;
        assert!(part.unwrap().bytes == bytes, "{status}");
        assert_eq!(
            asked(&server).await,
            ["/episode", "/old", "/old", "/episode", "/new"],
            "{status}"
        );
    }
}

/// A server whose first address says no is not asked twice.
#[tokio::test]
async fn a_refusal_keeps_its_status() {
    for status in [403, 404, 410, 429, 500] {
        let server = serving(ResponseTemplate::new(status)).await;
        let error = first_read(&address(&server)).await.err();
        let expected = MediaError::Fetch(FetchError::Status(status));
        assert_eq!(error, Some(expected));
        assert_eq!(asked(&server).await.len(), 1);
    }
}

#[tokio::test]
async fn ten_redirects_are_followed_and_an_eleventh_is_not() {
    let server = MockServer::start().await;
    for n in 0..11 {
        let next = redirect_to(&format!("/{}", n + 1));
        route(&server, &format!("/{n}"), next).await;
    }
    route(&server, "/11", File::new(sound(20), None)).await;
    let read = async |at: &str| first_read(&address(&server).join(at).unwrap()).await.err();
    assert_eq!(read("/1").await, None);
    let error = MediaError::Fetch(FetchError::TooManyRedirects);
    assert_eq!(read("/0").await, Some(error));
}

#[tokio::test]
async fn a_file_that_changed_is_not_mixed() {
    let (old, new) = (sound(4 * CHUNK), other_sound(4 * CHUNK));
    let longer = other_sound(4 * CHUNK + 4);
    for (before, after, bytes) in [
        // The server sees it by our `If-Range`, or we do by its answer.
        (Some("\"1\""), Some("\"2\""), &new),
        (Some("W/\"1\""), Some("W/\"2\""), &new),
        (None, None, &longer),
    ] {
        let file = File::new(old.clone(), before);
        let server = serving(file.clone()).await;
        let (media, key) = opened(&address(&server));
        media.read(&key, 0, Some(9)).await.unwrap();
        file.served(2).await;
        file.replace(bytes.clone(), after);
        let far = 3 * CHUNK as u64;
        let read = media.read(&key, far, Some(far)).await;
        assert_eq!(read.err(), Some(MediaError::Changed), "{before:?}");
        assert_eq!(media.problem(&key), Some(MediaError::Changed));
        let part = media.read(&key, 0, Some(4 * CHUNK as u64 - 1)).await;
        let part = part.unwrap();
        assert!(part.bytes == bytes[..4 * CHUNK], "{before:?}");
        assert_eq!(part.total, bytes.len() as u64);
        assert_eq!(media.problem(&key), None);
    }
}

/// Otherwise the player would get bytes of the new file after some of the old one.
#[tokio::test]
async fn a_change_that_was_seen_while_reading_ahead_is_told() {
    let old = sound(3 * CHUNK);
    let new = other_sound(3 * CHUNK);
    let file = File::new(old.clone(), Some("\"1\""));
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    media.read(&key, 0, Some(9)).await.unwrap();
    file.served(2).await;
    file.replace(new.clone(), Some("\"2\""));
    let at = CHUNK as u64;
    let error = loop {
        match media.read(&key, at, Some(at + 9)).await {
            Ok(part) => assert!(part.bytes == old[CHUNK..CHUNK + 10]),
            Err(error) => break error,
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(error, MediaError::Changed);
    let part = media.read(&key, at, Some(at + 9)).await.unwrap();
    assert!(part.bytes == new[CHUNK..CHUNK + 10]);
}

#[tokio::test]
async fn a_lost_connection_is_tried_once_more() {
    let bytes = sound(1_000);
    let head = "Content-Range: bytes 0-999/1000\r\nContent-Length: 1000\r\n";
    // How many are lost in a row, and how the first two reads end.
    let lost = MediaError::Fetch(FetchError::Network);
    for (losses, expected) in [(1, [None, None]), (2, [Some(lost), None])] {
        let body = bytes.clone();
        let url = raw(move |number, _| match number {
            // Before the answer, and in the middle of it.
            0 => (vec![], Then::Close),
            n if n < losses => (answer(206, head, &body[..500]), Then::Close),
            _ => (answer(206, head, &body), Then::Close),
        })
        .await;
        let (media, key) = opened(&url);
        for expected in expected {
            let read = media.read(&key, 0, None).await;
            assert_eq!(media.problem(&key), expected);
            assert_eq!(read.as_ref().err().copied(), expected);
            assert!(read.is_err() || read.unwrap().bytes == bytes);
        }
    }
}

#[tokio::test]
async fn the_type_comes_from_the_bytes() {
    let utf16 = |text: &str| -> Vec<u8> {
        let units = text.encode_utf16().flat_map(u16::to_le_bytes);
        [0xff, 0xfe].into_iter().chain(units).collect()
    };
    for (start, expected) in [
        (&b"ID3\x03\0\0\0\0\0\0"[..], Some("audio/mpeg")),
        (b"\xff\xfb\x90\x64\0\0", Some("audio/mpeg")),
        (b"\xff\xf3\x40\xc0\0\0", Some("audio/mpeg")),
        (b"\0\0\0\x20ftypM4A \0\0\0\0", Some("audio/mp4")),
        (b"\0\0\0\x20ftypM4B \0\0\0\0", Some("audio/mp4")),
        (b"\0\0\0\x20ftypisom\0\0\0\0", Some("video/mp4")),
        (b"\xff\xf1\x50\x80\0\0", Some("audio/aac")),
        (b"\xff\xf9\x50\x80\0\0", Some("audio/aac")),
        (b"OggS\0\x02", Some("audio/ogg")),
        (b"fLaC\0\0", Some("audio/flac")),
        (b"RIFF\x24\0\0\0WAVEfmt ", Some("audio/wav")),
        (b"<!DOCTYPE html><title>Log in</title>", None),
        (b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", None),
        (b"#EXTM3U\n#EXTINF:9,\nhttp://127.0.0.1/a.ts", None),
        (b"\xef\xbb\xbf#EXTM3U\nhttp://127.0.0.1/a.ts", None),
        (b"<?xml version=\"1.0\"?><MPD></MPD>", None),
        (b"[playlist]\nFile1=http://127.0.0.1/a.mp3", None),
        // They begin like sound, whose version, rate or kind does not exist.
        (&utf16("#EXTM3U\nhttp://127.0.0.1/a.ts"), None),
        (&utf16("<html>"), None),
        (b"\xff\xfb\xff\xff\0\0", None),
        (b"RIFF\x24\0\0\0WEBPVP8 ", None),
        (b"ID3", None),
        (b"\xff", None),
        (b"\0\0\0\x20ftyp", None),
    ] {
        for claimed in ["audio/mpeg", "text/html"] {
            let end = start.len() - 1;
            let honest = ResponseTemplate::new(206)
                .insert_header("content-range", format!("bytes 0-{end}/{}", start.len()))
                .set_body_raw(start, claimed);
            let read = first_read(&address(&serving(honest).await)).await;
            let name = String::from_utf8_lossy(start);
            match expected {
                Some(mime) => assert_eq!(read.unwrap().mime, mime, "{name}"),
                None => assert_eq!(read.err(), Some(MediaError::NotMedia), "{name}"),
            }
        }
    }
    let empty = serving(File::new(vec![], None)).await;
    let error = first_read(&address(&empty)).await.err();
    assert_eq!(error, Some(MediaError::OutOfRange));
}

#[tokio::test]
async fn a_redirect_cannot_reach_a_private_address() {
    let secret = serving(File::new(sound(20), None)).await;
    for place in [&secret.uri(), "http://169.254.169.254/latest/meta-data"] {
        let to = redirect_to(place);
        let error = first_read(&address(&serving(to).await)).await.err();
        let expected = MediaError::Fetch(FetchError::BlockedAddress);
        assert_eq!(error, Some(expected), "{place}");
    }
    assert!(asked(&secret).await.is_empty());
}

#[tokio::test]
async fn an_allowed_private_host_is_only_for_its_file() {
    let server = serving(File::new(sound(20), None)).await;
    let url = address(&server);
    let media = Media::new(Arc::new(Fetcher::new(HashSet::new())));
    media.open(key(1), url.clone(), Some(place(&url)));
    assert!(media.read(&key(1), 0, None).await.is_ok());
    let blocked = MediaError::Fetch(FetchError::BlockedAddress);
    media.open(key(2), url.clone(), None);
    assert_eq!(media.read(&key(2), 0, None).await.err(), Some(blocked));
    // Nor another place than the one that was allowed.
    media.open(key(3), url.clone(), Some(("127.0.0.1".into(), 1)));
    assert_eq!(media.read(&key(3), 0, None).await.err(), Some(blocked));
    // The same file is no longer allowed.
    media.open(key(3), url.clone(), Some(place(&url)));
    assert!(media.read(&key(3), 0, None).await.is_ok());
    media.open(key(3), url, None);
    assert_eq!(media.read(&key(3), 0, None).await.err(), Some(blocked));
    assert_eq!(asked(&server).await.len(), 2);
}

/// The body never comes, so whoever waited for it would not end.
#[tokio::test]
async fn a_server_that_sends_the_whole_file_is_not_read() {
    let head = "Content-Length: 4000000000\r\n";
    let url = raw(move |_, _| (answer(200, head, b""), Then::Hang)).await;
    assert_eq!(first_read(&url).await.err(), Some(MediaError::NoRanges));
}

#[tokio::test]
async fn a_part_that_is_not_what_was_asked_is_refused() {
    let body = sound(100);
    for range in [
        "",
        "Content-Range: bytes 1-100/200\r\n",
        "Content-Range: bytes 0-99/*\r\n",
        "Content-Range: bytes */100\r\n",
        "Content-Range: bytes 0-99/18446744073709551616\r\n",
        "Content-Range: bytes 0-18446744073709551615/18446744073709551615\r\n",
        "Content-Range: bytes 0-99/99\r\n",
        "Content-Range: bytes 0-99/0\r\n",
        "Content-Range: bytes +0-99/100\r\n",
        "Content-Range: bytes 0-99/100, bytes 0-99/100\r\n",
        "Content-Range: items 0-99/100\r\n",
        // Less than the whole file, which would fit.
        "Content-Range: bytes 0-99/200\r\n",
        // More follows than it says.
        "Content-Range: bytes 0-49/50\r\n",
        "Content-Range: bytes 0-99/100\r\nContent-Encoding: br\r\n",
    ] {
        let answer = answer(206, range, &body);
        let url = raw(move |_, _| (answer.clone(), Then::Close)).await;
        let error = first_read(&url).await.err();
        assert_eq!(error, Some(MediaError::NoRanges), "{range}");
    }
}

/// 100,000 zero bytes that say they are 50, compressed with gzip.
#[tokio::test]
async fn what_expands_is_refused() {
    let mut bomb =
        b"\x1f\x8b\x08\0\0\0\0\0\x02\x13\xed\xc1\x31\x01\0\0\0\xc2\xa0\xf5\x4f\x6d\x0d\x0f\xa0"
            .to_vec();
    bomb.extend([0; 72]);
    bomb.extend(b"\x80\x57\x03\x7d\x95\x11\xd4\xa0\x86\x01\x00");
    let head = "Content-Range: bytes 0-49/50\r\nContent-Encoding: gzip\r\n";
    let answer = answer(206, head, &bomb);
    let url = raw(move |_, request| {
        assert!(
            request
                .to_lowercase()
                .contains("accept-encoding: identity\r\n")
        );
        (answer.clone(), Then::Close)
    })
    .await;
    assert_eq!(first_read(&url).await.err(), Some(MediaError::NoRanges));
}

#[tokio::test]
async fn a_server_that_hardly_sends_anything_is_given_up() {
    let head = "Content-Range: bytes 0-99999/100000\r\nContent-Length: 100000\r\n";
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let url = raw(move |_, _| {
        count.fetch_add(1, Ordering::Relaxed);
        (answer(206, head, b"ID3"), Then::Drip)
    })
    .await;
    // It would take a day, so the short limit makes no difference on a slow computer.
    let fetcher = allowing(&url).https_only(Duration::from_secs(2));
    let media = Media::new(Arc::new(fetcher));
    media.open(key(1), url, None);
    let error = media.read(&key(1), 0, None).await.err();
    assert_eq!(error, Some(MediaError::Fetch(FetchError::Timeout)));
    assert_eq!(requests.load(Ordering::Relaxed), 1, "it is not asked again");
}

#[tokio::test]
async fn too_much_is_refused() {
    let huge = 4_u64 << 30;
    for (total, expected) in [(huge, None), (huge + 1, Some(MediaError::TooLarge))] {
        let head = format!("Content-Range: bytes 0-{}/{total}\r\n", CHUNK - 1);
        let answer = answer(206, &head, &sound(CHUNK));
        let url = raw(move |_, _| (answer.clone(), Then::Close)).await;
        assert_eq!(first_read(&url).await.err(), expected, "{total}");
    }
    let most = 8 * MB as u64;
    let server = serving(File::new(sound(9 * MB), None)).await;
    let (media, key) = opened(&address(&server));
    let part = media.read(&key, 7, Some(most + 6)).await.unwrap();
    assert_eq!(part.bytes.len() as u64, most);
    let read = media.read(&key, 7, Some(most + 7)).await;
    assert_eq!(read.err(), Some(MediaError::TooLarge));
}

/// Each read of what is no sound asks again, because it could be there later.
#[tokio::test]
async fn the_traffic_of_a_file_has_an_end() {
    let page = [b"<html>".to_vec(), vec![b' '; CHUNK - 6]].concat();
    let file = File::new(page, None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    let most = 64 * MB / CHUNK;
    for _ in 0..most {
        let read = media.read(&key, 0, None).await;
        assert_eq!(read.err(), Some(MediaError::NotMedia));
    }
    for _ in 0..3 {
        let read = media.read(&key, 0, None).await;
        assert_eq!(read.err(), Some(MediaError::TooLarge));
    }
    file.served(most).await;
}

/// What was loaded of the old one still counts, but against the size that the file had.
#[tokio::test]
async fn a_long_file_that_changed_can_still_be_read() {
    let bytes = sound(33 * MB);
    let file = File::new(bytes.clone(), Some("\"1\""));
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    for _ in 0..2 {
        for start in (0..bytes.len()).step_by(MB) {
            media.read(&key, start as u64, None).await.unwrap();
        }
    }
    file.replace(bytes, Some("\"2\""));
    let read = media.read(&key, 0, None).await;
    assert_eq!(read.err(), Some(MediaError::Changed));
    assert!(media.read(&key, 0, None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thousand_reads_ask_two_at_a_time_and_nothing_twice() {
    const PARTS: usize = 20;
    let bytes = Arc::new(sound(PARTS * CHUNK));
    // How many requests run now, how many ran together at most, and all of them.
    let counts = Arc::new(<[AtomicUsize; 3]>::default());
    let (file, seen) = (bytes.clone(), counts.clone());
    let url = raw_later(move |_, request| {
        let (file, seen) = (file.clone(), seen.clone());
        async move {
            let [running, most, all] = &*seen;
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            all.fetch_add(1, Ordering::SeqCst);
            let request = request.to_lowercase();
            let asked = request
                .lines()
                .find_map(|line| line.strip_prefix("range: "));
            let (start, end) = range(asked.unwrap());
            // So that others would come meanwhile.
            tokio::time::sleep(Duration::from_millis(20)).await;
            let head = format!("Content-Range: bytes {start}-{end}/{}\r\n", file.len());
            let answer = answer(206, &head, &file[start..=end]);
            // Before the answer, after which the next request may come.
            running.fetch_sub(1, Ordering::SeqCst);
            (answer, Then::Close)
        }
    })
    .await;
    let (media, key) = opened(&url);
    let media = Arc::new(media);
    let reads = (0..1_000).map(|n| {
        let (media, key, bytes) = (media.clone(), key.clone(), bytes.clone());
        tokio::spawn(async move {
            let start = n * 10_487 % (bytes.len() - 100);
            let part = media
                .read(&key, start as u64, Some(start as u64 + 99))
                .await;
            assert!(part.unwrap().bytes == bytes[start..start + 100], "{n}");
        })
    });
    for read in reads.collect::<Vec<_>>() {
        read.await.unwrap();
    }
    let [_, most, all] = &*counts;
    assert_eq!(all.load(Ordering::SeqCst), PARTS);
    assert!(most.load(Ordering::SeqCst) <= 2);
}

#[tokio::test]
async fn another_file_takes_the_place_of_the_first() {
    let silent = raw(|_, _| (vec![], Then::Hang)).await;
    let server = serving(File::new(sound(20), None)).await;
    let url = address(&server);
    let allowed = HashSet::from([place(&silent), place(&url)]);
    let media = Arc::new(Media::new(Arc::new(Fetcher::new(allowed))));
    let read = media.read(&key(1), 0, None).await;
    assert_eq!(read.err(), Some(MediaError::NotOpen));
    assert_eq!(media.problem(&key(1)), Some(MediaError::NotOpen));

    media.open(key(1), silent, None);
    assert_eq!(media.problem(&key(1)), None);
    // More than may ask, so that some would keep the new file from being asked.
    let waiting = [0, 1, 2].map(|_| {
        let media = media.clone();
        tokio::spawn(async move { media.read(&key(1), 0, None).await.err() })
    });
    tokio::task::yield_now().await;
    media.open(key(2), url, None);
    assert!(media.read(&key(2), 0, None).await.is_ok());
    for read in waiting {
        assert_eq!(read.await.unwrap(), Some(MediaError::NotOpen));
    }
    let read = media.read(&key(1), 0, None).await;
    assert_eq!(read.err(), Some(MediaError::NotOpen));
    assert_eq!(media.problem(&key(2)), None);
}

/// Two requests of the player can both find that a file is not open.
#[tokio::test]
async fn opening_the_same_file_again_keeps_it() {
    let file = File::new(sound(20), None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    media.read(&key, 0, None).await.unwrap();
    media.open(key.clone(), address(&server), None);
    media.read(&key, 0, None).await.unwrap();
    file.served(1).await;
}

#[tokio::test]
async fn a_part_tells_what_the_next_request_needs() {
    let server = MockServer::start().await;
    let to = redirect_to("/file");
    route(&server, "/episode", to).await;
    route(&server, "/file", File::new(sound(1_000), Some("\"1\""))).await;
    let busy = ResponseTemplate::new(503)
        .insert_header("retry-after", "60")
        .set_body_string("later");
    route(&server, "/busy", busy).await;
    let url = address(&server);
    let fetcher = allowing(&url);
    let get = async |at: &str, if_range: Option<&str>| {
        let request = PartRequest {
            url: url.join(at).unwrap(),
            start: 100,
            len: 50,
            if_range: if_range.map(str::to_owned),
        };
        fetcher.get_part(request).await.ok().unwrap()
    };
    let part = get("/episode", Some("\"1\"")).await;
    assert_eq!((part.status, part.total), (206, Some(1_000)));
    assert_eq!(part.final_url.path(), "/file");
    assert_eq!(part.etag.as_deref(), Some("\"1\""));
    assert!(part.bytes == sound(1_000)[100..150]);
    // A weak one is not allowed there, and each server would send the whole file.
    assert_eq!(get("/file", Some("W/\"1\"")).await.status, 206);
    let whole = get("/file", Some("\"2\"")).await;
    assert_eq!((whole.status, whole.bytes.len()), (200, 0));
    let busy = get("/busy", None).await;
    assert_eq!((busy.status, busy.bytes.len()), (503, 0));
    assert_eq!(busy.retry_after, Some(Duration::from_secs(60)));
    // Only the place that gave the tag hears of it.
    let other = serving(File::new(sound(1_000), Some("\"1\""))).await;
    let to = redirect_to(&other.uri());
    route(&server, "/elsewhere", to).await;
    let fetcher = Fetcher::new(HashSet::from([place(&url), place(&address(&other))]));
    let request = PartRequest {
        url: url.join("/elsewhere").unwrap(),
        start: 0,
        len: 50,
        if_range: Some("\"2\"".to_owned()),
    };
    assert_eq!(fetcher.get_part(request).await.ok().unwrap().status, 206);
    let requests = other.received_requests().await.unwrap();
    assert_eq!(header(&requests[0], "if-range"), None);
}
