//! Media files are read in parts, from servers that may lie about each of them.

use std::collections::HashSet;
use std::future::ready;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feedstone_core::fetch::{FetchError, Fetcher, PartRequest};
use feedstone_core::media::{Item, Key, Media, MediaError, Part};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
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

/// How a file of each type begins that is played.
const PLAYED: [(&[u8], &str); 11] = [
    (b"ID3\x03\0\0\0\0\0\0", "audio/mpeg"),
    (b"\xff\xfb\x90\x64\0\0", "audio/mpeg"),
    (b"\xff\xf3\x40\xc0\0\0", "audio/mpeg"),
    (b"\0\0\0\x20ftypM4A \0\0\0\0", "audio/mp4"),
    (b"\0\0\0\x20ftypM4B \0\0\0\0", "audio/mp4"),
    (b"\0\0\0\x20ftypisom\0\0\0\0", "video/mp4"),
    (b"\xff\xf1\x50\x80\0\0", "audio/aac"),
    (b"\xff\xf9\x50\x80\0\0", "audio/aac"),
    (b"OggS\0\x02", "audio/ogg"),
    (b"fLaC\0\0", "audio/flac"),
    (b"RIFF\x24\0\0\0WAVEfmt ", "audio/wav"),
];

/// A place in a movie that names another file.
const THERE: &[u8] = b"\0\0\0\x20rdrf\0\0\0\0url \0\0\0\x0chttp://a/b\0";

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

/// Lets all that can go on do so.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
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

/// Has given out the first nine loads, so that a test can write their numbers.
fn media_with(fetcher: Fetcher) -> Media {
    let media = Media::new(Arc::new(fetcher));
    for number in 1..10 {
        assert_eq!(media.next_load(), number);
    }
    media
}

/// With the file at this address open.
fn opened(url: &Url) -> (Media, Key) {
    let media = media_with(allowing(url));
    media.open(1, key(1), url.clone(), None).unwrap();
    (media, key(1))
}

fn address(server: &MockServer) -> Url {
    server.uri().parse().unwrap()
}

/// What the first read of a file gives.
async fn first_read(url: &Url) -> Result<Part, MediaError> {
    let (media, key) = opened(url);
    let read = media.read(1, &key, 0, Some(9)).await;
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
                    // Until the client leaves, so that no connections pile up.
                    Then::Hang => while stream.read_u8().await.is_ok() {},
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
            .read(1, &key, start as u64, end.map(|end| end as u64))
            .await
            .unwrap();
        assert!(part.bytes == bytes[start..=expected], "{start}-{end:?}");
        assert_eq!((part.start, part.total), (start as u64, total as u64));
        assert_eq!(part.mime, "audio/mpeg");
    }
    let total = total as u64;
    for (start, end) in [(total, None), (u64::MAX, Some(u64::MAX)), (9, Some(8))] {
        let read = media.read(1, &key, start, end).await;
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
        let part = media.read(1, &key, start as u64, Some(end as u64)).await;
        assert!(part.unwrap().bytes == bytes[start..=end]);
    }
    file.served(2).await;
    // What was read ahead is there, and only now the next one is asked.
    media
        .read(1, &key, CHUNK as u64, Some(CHUNK as u64))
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
        media.read(1, &key, at, Some(at)).await.unwrap();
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
        .read(1, &key, 0, Some(4 * CHUNK as u64 - 1))
        .await
        .unwrap();
    assert_eq!(
        asked(&server).await,
        ["/episode", "/counter", "/file", "/file", "/file", "/file"]
    );
}

#[tokio::test]
async fn an_address_that_has_expired_is_looked_up_again() {
    for status in [400, 401, 403, 404, 410] {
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
        let part = media.read(1, &key, 0, Some(2 * CHUNK as u64 - 1)).await;
        assert!(part.unwrap().bytes == bytes, "{status}");
        assert_eq!(
            asked(&server).await,
            ["/episode", "/old", "/old", "/episode", "/new"],
            "{status}"
        );
    }
}

/// The server wants a pause, so another request would be wrong.
#[tokio::test]
async fn a_last_place_that_wants_a_pause_is_left_alone() {
    let server = MockServer::start().await;
    route(&server, "/episode", redirect_to("/file")).await;
    let (file, asks) = (File::new(sound(2 * CHUNK), None), AtomicUsize::new(0));
    let place = move |request: &Request| match asks.fetch_add(1, Ordering::Relaxed) {
        0 => file.respond(request),
        _ => ResponseTemplate::new(429),
    };
    route(&server, "/file", place).await;
    let (media, key) = opened(&address(&server).join("/episode").unwrap());
    let read = media.read(1, &key, 0, Some(2 * CHUNK as u64 - 1)).await;
    let expected = MediaError::Fetch(FetchError::Status(429));
    assert_eq!(read.err(), Some(expected));
    assert_eq!(asked(&server).await, ["/episode", "/file", "/file"]);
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
        media.read(1, &key, 0, Some(9)).await.unwrap();
        file.served(2).await;
        file.replace(bytes.clone(), after);
        let far = 3 * CHUNK as u64;
        // The player that has bytes of the old one never gets any of the new one.
        for start in [far, 0, far] {
            let read = media.read(1, &key, start, Some(start)).await;
            assert_eq!(read.err(), Some(MediaError::Changed), "{before:?}");
        }
        assert_eq!(media.problem(&key), Some(MediaError::Changed));
        media.open(2, key.clone(), address(&server), None).unwrap();
        assert_eq!(media.problem(&key), None);
        let part = media.read(2, &key, 0, Some(4 * CHUNK as u64 - 1)).await;
        let part = part.unwrap();
        assert!(part.bytes == bytes[..4 * CHUNK], "{before:?}");
        assert_eq!(part.total, bytes.len() as u64);
    }
}

/// Otherwise the player would get bytes of the new file after some of the old one.
#[tokio::test]
async fn a_change_that_was_seen_while_reading_ahead_is_told() {
    let old = sound(3 * CHUNK);
    let file = File::new(old.clone(), Some("\"1\""));
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    media.read(1, &key, 0, Some(9)).await.unwrap();
    file.served(2).await;
    file.replace(other_sound(3 * CHUNK), Some("\"2\""));
    let at = CHUNK as u64;
    let error = loop {
        match media.read(1, &key, at, Some(at + 9)).await {
            Ok(part) => assert!(part.bytes == old[CHUNK..CHUNK + 10]),
            Err(error) => break error,
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert_eq!(error, MediaError::Changed);
}

/// The long read has a part of the old file already, and gets the next one of the new file.
#[tokio::test]
async fn a_long_read_ends_when_another_one_sees_the_change() {
    let old = Arc::new(sound(4 * CHUNK));
    let new = Arc::new(other_sound(4 * CHUNK));
    let (is_new, gate) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(Semaphore::new(0)),
    );
    let (is_other, opens) = (is_new.clone(), gate.clone());
    let started = Arc::new(AtomicUsize::new(0));
    let count = started.clone();
    let url = raw_later(move |_, request| {
        let (old, new) = (old.clone(), new.clone());
        let (is_new, gate, count) = (is_new.clone(), gate.clone(), count.clone());
        async move {
            let (start, end) = asked_range(&request);
            count.fetch_add(1, Ordering::SeqCst);
            if start == CHUNK {
                gate.acquire().await.unwrap().forget();
            }
            match is_new.load(Ordering::SeqCst) {
                true => (part_of(&new, start, end, "ETag: \"2\"\r\n"), Then::Close),
                false => (part_of(&old, start, end, "ETag: \"1\"\r\n"), Then::Close),
            }
        }
    })
    .await;
    let (media, key) = opened(&url);
    let media = Arc::new(media);
    media.read(1, &key, 0, Some(9)).await.unwrap();
    let long = {
        let (media, key) = (media.clone(), key.clone());
        let end = Some(2 * CHUNK as u64 - 1);
        tokio::spawn(async move { media.read(1, &key, 0, end).await.err() })
    };
    // The first part, and the second one, for which the long read waits.
    until(|| started.load(Ordering::SeqCst) >= 2).await;
    settle().await;
    is_other.store(true, Ordering::SeqCst);
    let far = 3 * CHUNK as u64;
    let read = media.read(1, &key, far, Some(far)).await;
    assert_eq!(read.err(), Some(MediaError::Changed));
    opens.add_permits(9);
    assert_eq!(long.await.unwrap(), Some(MediaError::Changed));
}

/// With the same length and without a tag, nothing else tells it.
#[tokio::test]
async fn a_part_that_was_forgotten_must_be_the_same_again() {
    let mut list = b"#EXTM3U\n#EXTINF:9,\nhttp://127.0.0.1/a.ts\n".to_vec();
    list.resize(36 * CHUNK, b'\n');
    let old = sound(36 * CHUNK);
    let mut index = old.clone();
    index[2 * CHUNK + 7] ^= 1;
    for (other, number) in [(list, 0), (index, 2)] {
        let file = File::new(old.clone(), None);
        let server = serving(file.clone()).await;
        let (media, key) = opened(&address(&server));
        for n in 0..36 {
            let at = (n * CHUNK) as u64;
            media.read(1, &key, at, Some(at)).await.unwrap();
        }
        file.served(36).await;
        // It still knows the hash, also for a new load.
        media.open(2, key.clone(), address(&server), None).unwrap();
        file.replace(other, None);
        let at = (number * CHUNK) as u64;
        let read = media.read(2, &key, at, Some(at + 9)).await;
        assert_eq!(read.err(), Some(MediaError::Changed), "{number}");
    }
}

/// Each server behind a name can write its own tag for the same file.
#[tokio::test]
async fn servers_with_other_tags_change_nothing_for_good() {
    let bytes = sound(9 * CHUNK);
    for (tags, changes) in [(["\"a\"", "\"b\""], 1), (["\"a\"", "W/\"a\""], 0)] {
        let content = bytes.clone();
        let url = raw(move |number, request| {
            let (start, end) = asked_range(request);
            let tag = format!("ETag: {}\r\n", tags[number % 2]);
            (part_of(&content, start, end, &tag), Then::Close)
        })
        .await;
        let (media, key) = opened(&url);
        let mut load = 1;
        for start in (0..bytes.len()).step_by(CHUNK) {
            let end = Some(start as u64 + 9);
            let mut read = media.read(load, &key, start as u64, end).await;
            if read.as_ref().err() == Some(&MediaError::Changed) {
                load += 1;
                media.open(load, key.clone(), url.clone(), None).unwrap();
                read = media.read(load, &key, start as u64, end).await;
            }
            assert!(read.unwrap().bytes == bytes[start..start + 10]);
        }
        assert_eq!(load, 1 + changes, "{tags:?}");
    }
}

#[tokio::test]
async fn a_lost_connection_is_tried_once_more() {
    let bytes = sound(1_000);
    let head = "Content-Range: bytes 0-999/1000\r\nContent-Length: 1000\r\n";
    // How many are lost in a row, and how the first two reads end.
    let lost = MediaError::Fetch(FetchError::Network);
    for (losses, first) in [(1, None), (2, Some(lost))] {
        let body = bytes.clone();
        let url = raw(move |number, _| match number {
            // Before the answer, and in the middle of it.
            0 => (vec![], Then::Close),
            n if n < losses => (answer(206, head, &body[..500]), Then::Close),
            _ => (answer(206, head, &body), Then::Close),
        })
        .await;
        let (media, key) = opened(&url);
        for expected in [first, None] {
            let read = media.read(1, &key, 0, None).await;
            assert_eq!(media.problem(&key), first);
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
    let refused = [
        &b"<!DOCTYPE html><title>Log in</title>"[..],
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        b"#EXTM3U\n#EXTINF:9,\nhttp://127.0.0.1/a.ts",
        b"\xef\xbb\xbf#EXTM3U\nhttp://127.0.0.1/a.ts",
        b"<?xml version=\"1.0\"?><MPD></MPD>",
        b"[playlist]\nFile1=http://127.0.0.1/a.mp3",
        // They begin like sound, whose version, rate or kind does not exist.
        &utf16("#EXTM3U\nhttp://127.0.0.1/a.ts"),
        &utf16("<html>"),
        b"\xff\xfb\xff\xff\0\0",
        b"RIFF\x24\0\0\0WEBPVP8 ",
        // Pictures, and a file that can only name others.
        b"\0\0\0\x1cftypavif\0\0\0\0",
        b"\0\0\0\x1cftypheic\0\0\0\0",
        b"\0\0\0\x14ftypqt  \0\0\0\0qt  ",
        b"ID3",
        b"\xff",
        b"\0\0\0\x20ftyp",
    ];
    let played = PLAYED.map(|(start, mime)| (start, Some(mime)));
    let refused = refused.map(|start| (start, None));
    for (start, expected) in played.into_iter().chain(refused) {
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

/// AVFoundation would ask the server that such a file names.
#[tokio::test]
async fn a_file_that_names_another_is_refused_wherever_it_does_so() {
    let start = b"\0\0\0\x10ftypisom\0\0\0\0";
    let mp4 = |place: usize| {
        let mut file = vec![0xaa; 3 * CHUNK];
        file[..start.len()].copy_from_slice(start);
        file[place..place + THERE.len()].copy_from_slice(THERE);
        file
    };
    let places = [
        20,
        CHUNK - 31,
        CHUNK - 10,
        CHUNK,
        CHUNK + 5,
        2 * CHUNK - 7,
        3 * CHUNK - 40,
    ];
    for place in places {
        // Forwards, and with the later parts first.
        for order in [[0, 1, 2], [2, 1, 0]] {
            let server = serving(File::new(mp4(place), None)).await;
            let (media, key) = opened(&address(&server));
            let mut got = vec![0; 3 * CHUNK];
            for number in order {
                let start = number * CHUNK;
                let read = media.read(1, &key, start as u64, Some((start + CHUNK - 1) as u64));
                match read.await {
                    Ok(part) => got[start..start + CHUNK].copy_from_slice(&part.bytes),
                    Err(error) => assert_eq!(error, MediaError::NotMedia, "{place}"),
                }
            }
            assert!(
                got[place..place + THERE.len()] != THERE[..],
                "{place} {order:?}"
            );
            assert_eq!(media.problem(&key), Some(MediaError::NotMedia), "{place}");
        }
    }
}

/// The player decides by itself what a file is, whatever we call it.
#[tokio::test]
async fn every_type_that_is_played_is_searched() {
    for (start, mime) in PLAYED {
        let mut file = vec![0; 2 * CHUNK];
        file[..start.len()].copy_from_slice(start);
        // Far from the ends of a chunk, which are looked at once more with the next one.
        let place = CHUNK + 1_000;
        file[place..place + THERE.len()].copy_from_slice(THERE);
        let server = serving(File::new(file, None)).await;
        let (media, key) = opened(&address(&server));
        let read = media.read(1, &key, 0, Some(9)).await;
        assert_eq!(read.unwrap().mime, mime);
        let read = media.read(1, &key, CHUNK as u64, None).await;
        assert_eq!(read.err(), Some(MediaError::NotMedia), "{mime}");
    }
}

/// A file that is too long to be built: zeros, but for some places.
struct Sparse {
    length: u64,
    places: Vec<(u64, Vec<u8>)>,
}

impl Respond for Sparse {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let (start, end) = range(&header(request, "range").unwrap());
        let end = end.min(self.length as usize - 1);
        let mut part = vec![0; end + 1 - start];
        for (place, bytes) in &self.places {
            for (at, byte) in (*place as usize..).zip(bytes) {
                if (start..=end).contains(&at) {
                    part[at - start] = *byte;
                }
            }
        }
        ResponseTemplate::new(206)
            .insert_header(
                "content-range",
                format!("bytes {start}-{end}/{}", self.length),
            )
            .set_body_bytes(part)
    }
}

/// The first four bytes of a movie are the size of its first box, and they can be those of sound.
/// AVFoundation then plays the movie, and asks for the file that it names.
#[tokio::test]
async fn a_movie_that_begins_like_sound_is_refused() {
    let movie = [b"\0\0\0\x30rmra\0\0\0\x28rmda", THERE].concat();
    let moov = [b"\0\0\0\x38moov", &movie[..]].concat();
    for start in [
        *b"ID3\x03",
        *b"ID3\0",
        *b"OggS",
        *b"fLaC",
        *b"RIFF",
        *b"\xff\xfb\x90\0",
        *b"\xff\xf1\x50\x80",
    ] {
        let size = u64::from(u32::from_be_bytes(start));
        let more: &[u8] = if start == *b"RIFF" { b"WAVE" } else { b"" };
        let begin = |name: &[u8]| [&start, name, more].concat();
        // The movie in the first box, and in the one after it.
        let inside = Sparse {
            length: size,
            places: vec![(0, [begin(b"moov"), movie.clone()].concat())],
        };
        let after = |name| Sparse {
            length: size + moov.len() as u64,
            places: vec![(0, begin(name)), (size, moov.clone())],
        };
        let shown = start.escape_ascii();
        for file in [inside, after(b"free")] {
            let error = first_read(&address(&serving(file).await)).await.err();
            assert_eq!(error, Some(MediaError::NotMedia), "{shown}");
        }
        // Nothing tells at the start of this one, but the search finds the name.
        let server = serving(after(b"abcd")).await;
        let (media, key) = opened(&address(&server));
        assert!(media.read(1, &key, 0, Some(9)).await.is_ok(), "{shown}");
        let read = media.read(1, &key, size, None).await;
        assert_eq!(read.err(), Some(MediaError::NotMedia), "{shown}");
    }
}

/// Also what was loaded before, and without asking the server again.
#[tokio::test]
async fn a_file_that_names_another_is_not_read_any_more() {
    let mut file = sound(3 * CHUNK);
    file[CHUNK..CHUNK + THERE.len()].copy_from_slice(THERE);
    let file = File::new(file, None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    // This also reads the second chunk, ahead.
    let _ = media.read(1, &key, 0, Some(9)).await;
    file.served(2).await;
    let read = media.read(1, &key, CHUNK as u64, None).await;
    assert_eq!(read.err(), Some(MediaError::NotMedia));
    for start in [0, 2 * CHUNK as u64] {
        let read = media.read(1, &key, start, Some(start + 9)).await;
        assert_eq!(read.err(), Some(MediaError::NotMedia), "{start}");
    }
    file.served(2).await;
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
    let media = media_with(Fetcher::new(HashSet::new()));
    media
        .open(1, key(1), url.clone(), Some(place(&url)))
        .unwrap();
    assert!(media.read(1, &key(1), 0, None).await.is_ok());
    let blocked = MediaError::Fetch(FetchError::BlockedAddress);
    media.open(2, key(2), url.clone(), None).unwrap();
    assert_eq!(media.read(2, &key(2), 0, None).await.err(), Some(blocked));
    // Nor another place than the one that was allowed.
    media
        .open(3, key(3), url.clone(), Some(("127.0.0.1".into(), 1)))
        .unwrap();
    assert_eq!(media.read(3, &key(3), 0, None).await.err(), Some(blocked));
    // The same file, allowed and then no longer.
    let allowed = Some(place(&url));
    media.open(4, key(3), url.clone(), allowed).unwrap();
    assert!(media.read(4, &key(3), 0, None).await.is_ok());
    media.open(5, key(3), url, None).unwrap();
    let read = media.read(5, &key(3), 0, None).await;
    assert_eq!(read.err(), Some(blocked));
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

#[tokio::test]
async fn the_unit_of_a_part_may_have_capitals() {
    let answer = answer(206, "Content-Range: Bytes 0-99/100\r\n", &sound(100));
    let url = raw(move |_, _| (answer.clone(), Then::Close)).await;
    assert!(first_read(&url).await.is_ok());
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

/// It would fit once it is unpacked, but nobody would count what came.
#[tokio::test]
async fn what_is_packed_is_refused_also_when_it_fits() {
    // An `ID3` and zeros, 50 bytes.
    let packed = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x13\xf3\x74\x31\x66\x61\x20\x09\x00\x00\x5a\xe6\x77\x08\x32\x00\x00\x00";
    let head = "Content-Range: bytes 0-49/50\r\nContent-Encoding: gzip\r\n";
    let answer = answer(206, head, packed);
    let url = raw(move |_, _| (answer.clone(), Then::Close)).await;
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
    // It would take a day, so the short limit makes no difference on a slow computer. The answer has to
    // begin in a third of it, and more than one byte has to come.
    let fetcher = allowing(&url).https_only(Duration::from_secs(3));
    let media = media_with(fetcher);
    media.open(1, key(1), url, None).unwrap();
    let key = key(1);
    let read = media.read(1, &key, 0, None);
    // Without a limit of its own the test would never end when the one of the fetcher is broken.
    let read = tokio::time::timeout(Duration::from_secs(60), read).await;
    let error = read.expect("it is given up").err();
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
    let part = media.read(1, &key, 7, Some(most + 6)).await.unwrap();
    assert_eq!(part.bytes.len() as u64, most);
    let read = media.read(1, &key, 7, Some(most + 7)).await;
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
        let read = media.read(1, &key, 0, None).await;
        assert_eq!(read.err(), Some(MediaError::NotMedia));
    }
    // Neither a new load nor another file in between gives more.
    for load in [2, 4] {
        media
            .open(load, key.clone(), address(&server), None)
            .unwrap();
        let read = media.read(load, &key, 0, None).await;
        assert_eq!(read.err(), Some(MediaError::TooMuchTraffic));
        let other = crate::key(9);
        media.open(load + 1, other, address(&server), None).unwrap();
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
            media.read(1, &key, start as u64, None).await.unwrap();
        }
    }
    file.replace(bytes, Some("\"2\""));
    let read = media.read(1, &key, 0, None).await;
    assert_eq!(read.err(), Some(MediaError::Changed));
    media.open(2, key.clone(), address(&server), None).unwrap();
    assert!(media.read(2, &key, 0, None).await.is_ok());
}

/// What is on its way counts from the start, because nobody waits for its end.
#[tokio::test]
async fn loads_that_are_replaced_again_and_again_have_an_end() {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let url = raw(move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        (vec![], Then::Hang)
    })
    .await;
    let media = media_with(allowing(&url));
    let most = 64 * MB / CHUNK;
    let key = key(1);
    let open = || {
        let load = media.next_load();
        media.open(load, key.clone(), url.clone(), None).unwrap();
        load
    };
    for number in 0..most {
        tokio::select! {
            read = media.read(open(), &key, 0, None) => panic!("{read:?}"),
            () = until(|| requests.load(Ordering::SeqCst) > number) => {}
        }
    }
    let read = media.read(open(), &key, 0, None).await;
    assert_eq!(read.err(), Some(MediaError::TooMuchTraffic));
}

/// A chunk is counted before it is asked, and this file is much shorter.
#[tokio::test]
async fn what_did_not_come_is_not_counted() {
    let file = File::new(sound(20), None);
    let server = serving(file.clone()).await;
    let media = media_with(allowing(&address(&server)));
    let more_than_most = 64 * MB / CHUNK + 1;
    for _ in 0..more_than_most {
        let load = media.next_load();
        media.open(load, key(1), address(&server), None).unwrap();
        assert!(media.read(load, &key(1), 0, None).await.is_ok());
        media.close(load);
    }
    file.served(more_than_most).await;
}

/// Nobody knows how much came before a failure, such as headers without end or a part that
/// does not fit.
#[tokio::test]
async fn a_request_that_fails_counts_as_a_whole_part() {
    let wrong = answer(206, "Content-Range: bytes 5-14/100\r\n", &sound(10));
    let lost = MediaError::Fetch(FetchError::Network);
    let most = 64 * MB / CHUNK;
    // Each read asks once more after a connection that was lost.
    for (sent, expected, asks) in [(vec![], lost, 2), (wrong, MediaError::NoRanges, 1)] {
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let url = raw(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
            (sent.clone(), Then::Close)
        })
        .await;
        let (media, key) = opened(&url);
        for _ in 0..most / asks {
            let read = media.read(1, &key, 0, None).await;
            assert_eq!(read.err(), Some(expected));
        }
        let read = media.read(1, &key, 0, None).await;
        assert_eq!(read.err(), Some(MediaError::TooMuchTraffic));
        assert_eq!(requests.load(Ordering::SeqCst), most);
    }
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
            let (start, end) = asked_range(&request);
            // So that others would come meanwhile.
            tokio::time::sleep(Duration::from_millis(20)).await;
            let answer = part_of(&file, start, end, "");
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
                .read(1, &key, start as u64, Some(start as u64 + 99))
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
async fn a_newer_load_takes_the_place_of_an_older_one() {
    let silent = raw(|_, _| (vec![], Then::Hang)).await;
    let server = serving(File::new(sound(20), None)).await;
    let url = address(&server);
    let allowed = HashSet::from([place(&silent), place(&url)]);
    let media = Arc::new(media_with(Fetcher::new(allowed)));
    let read = media.read(5, &key(1), 0, None).await;
    assert_eq!(read.err(), Some(MediaError::NotOpen));
    assert_eq!(media.problem(&key(1)), Some(MediaError::NotOpen));

    media.open(5, key(1), silent.clone(), None).unwrap();
    assert_eq!(media.problem(&key(1)), None);
    // More than may ask, so that some would keep the new file from being asked.
    let waiting = [0, 1, 2].map(|_| {
        let media = media.clone();
        tokio::spawn(async move { media.read(5, &key(1), 0, None).await.err() })
    });
    tokio::task::yield_now().await;
    let read = media.read(6, &key(2), 0, None).await;
    assert_eq!(read.err(), Some(MediaError::NotOpen));
    media.open(6, key(2), url.clone(), None).unwrap();
    assert!(media.read(6, &key(2), 0, None).await.is_ok());
    let replaced = Some(MediaError::Replaced);
    for read in waiting {
        assert_eq!(read.await.unwrap(), replaced);
    }
    // The old player asks again, and its handler would open the file: nothing changes. Nor may a load
    // have two files.
    for (load, key) in [(5, key(1)), (5, key(2)), (6, key(1)), (0, key(2))] {
        assert_eq!(media.read(load, &key, 0, None).await.err(), replaced);
        let open = media.open(load, key, silent.clone(), None);
        assert_eq!(open.err(), replaced, "{load}");
    }
    assert!(media.read(6, &key(2), 0, None).await.is_ok());
    assert_eq!(media.problem(&key(2)), None);
    assert_eq!(media.problem(&key(1)), None);
}

#[tokio::test]
async fn all_loads_end_together() {
    let silent = raw(|_, _| (vec![], Then::Hang)).await;
    let media = Arc::new(Media::new(Arc::new(allowing(&silent))));
    // Nothing was given out yet.
    media.close_all();
    let [open, given] = [0; 2].map(|_| media.next_load());
    media.open(open, key(1), silent.clone(), None).unwrap();
    let waiting = tokio::spawn({
        let media = media.clone();
        async move { media.read(open, &key(1), 0, None).await.err() }
    });
    tokio::task::yield_now().await;
    media.close_all();
    let replaced = Some(MediaError::Replaced);
    assert_eq!(waiting.await.unwrap(), replaced);
    for load in [open, given] {
        let error = media.open(load, key(1), silent.clone(), None).err();
        assert_eq!(error, replaced, "{load}");
    }
    let next = media.next_load();
    assert_eq!(media.open(next, key(1), silent, None), Ok(()));
}

/// Otherwise the highest number would lock the player until the app starts again.
#[tokio::test]
async fn a_number_that_was_never_given_does_nothing() {
    let server = serving(File::new(sound(20), None)).await;
    let url = address(&server);
    let media = Media::new(Arc::new(allowing(&url)));
    let key = key(1);
    let load = media.next_load();
    let replaced = Some(MediaError::Replaced);
    for is_open in [false, true] {
        for number in [0, load + 1, u64::MAX] {
            assert_eq!(media.read(number, &key, 0, None).await.err(), replaced);
            let open = media.open(number, key.clone(), url.clone(), None);
            assert_eq!(open.err(), replaced, "{number}");
            media.close(number);
            assert_eq!(media.problem(&key), None);
        }
        if !is_open {
            media.open(load, key.clone(), url.clone(), None).unwrap();
        }
        assert!(media.read(load, &key, 0, None).await.is_ok());
    }
    media.close(load);
    let next = media.next_load();
    media.open(next, key.clone(), url, None).unwrap();
    assert!(media.read(next, &key, 0, None).await.is_ok());
}

/// Two requests of the player can both find that a file is not open.
#[tokio::test]
async fn opening_the_same_file_again_keeps_it() {
    let file = File::new(sound(20), None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    // Also for a new load, as "Try again" makes.
    for load in [1, 1, 2] {
        media
            .open(load, key.clone(), address(&server), None)
            .unwrap();
        media.read(load, &key, 0, None).await.unwrap();
    }
    file.served(1).await;
}

#[tokio::test]
async fn a_file_that_was_closed_stays_closed() {
    let file = File::new(sound(20), None);
    let server = serving(file.clone()).await;
    let (media, key) = opened(&address(&server));
    media.open(3, key.clone(), address(&server), None).unwrap();
    // The bar of an older one closes late.
    media.close(2);
    assert!(media.read(3, &key, 0, None).await.is_ok());
    media.close(3);
    let read = media.read(3, &key, 0, None).await;
    assert_eq!(read.err(), Some(MediaError::Replaced));
    let open = media.open(3, key.clone(), address(&server), None);
    assert_eq!(open.err(), Some(MediaError::Replaced));
    assert_eq!(media.problem(&key), None);
    media.open(4, key.clone(), address(&server), None).unwrap();
    assert!(media.read(4, &key, 0, None).await.is_ok());
    // Nothing of it was kept.
    file.served(2).await;
}

#[tokio::test]
async fn a_problem_stays_until_the_next_load() {
    let bytes = sound(4 * CHUNK);
    let url = raw(move |_, request| {
        let (start, end) = asked_range(request);
        let answer = match start == 3 * CHUNK {
            true => answer(500, "", b""),
            false => part_of(&bytes, start, end, ""),
        };
        (answer, Then::Close)
    })
    .await;
    let (media, key) = opened(&url);
    let at = 3 * CHUNK as u64;
    let error = Some(MediaError::Fetch(FetchError::Status(500)));
    assert_eq!(media.read(1, &key, at, Some(at)).await.err(), error);
    media.read(1, &key, 0, Some(9)).await.unwrap();
    assert_eq!(media.problem(&key), error);
    media.open(2, key.clone(), url, None).unwrap();
    assert_eq!(media.problem(&key), None);
}

/// The player does not say that it gave up an older place when the user jumps.
#[tokio::test]
async fn the_newest_read_goes_first() {
    let bytes = Arc::new(sound(40 * CHUNK));
    let gate = Arc::new(Semaphore::new(0));
    let order = Arc::new(Mutex::new(Vec::new()));
    let (opens, seen) = (gate.clone(), order.clone());
    let url = raw_later(move |_, request| {
        let (bytes, gate, order) = (bytes.clone(), gate.clone(), order.clone());
        async move {
            let (start, end) = asked_range(&request);
            order.lock().unwrap().push(start / CHUNK);
            if ![0, 39 * CHUNK].contains(&start) {
                gate.acquire().await.unwrap().forget();
            }
            (part_of(&bytes, start, end, ""), Then::Close)
        }
    })
    .await;
    let (media, key) = opened(&url);
    let media = Arc::new(media);
    // Loads the first part and the last one, after which there is nothing to read ahead.
    let last = 39 * CHUNK as u64;
    media.read(1, &key, last, Some(last)).await.unwrap();
    let count = || seen.lock().unwrap().len();
    assert_eq!(count(), 2);
    let read = |from: usize, to: usize| {
        let (media, key) = (media.clone(), key.clone());
        let (start, end) = ((from * CHUNK) as u64, (to * CHUNK) as u64);
        tokio::spawn(async move { media.read(1, &key, start, Some(end)).await.map(|_| ()) })
    };
    // A long one takes both turns, and wants more.
    let mut reads = vec![read(5, 12)];
    until(|| count() == 4).await;
    for place in [20, 25, 30] {
        reads.push(read(place, place));
        // Each has its place in the line before the next one comes.
        settle().await;
    }
    for turns in 5..=7 {
        opens.add_permits(1);
        until(|| count() == turns).await;
    }
    assert_eq!(seen.lock().unwrap()[4..], [30, 25, 20]);
    opens.add_permits(99);
    for read in reads {
        read.await.unwrap().unwrap();
    }
}

/// Long reads that the player gave up may hold all the memory for answers.
#[tokio::test]
async fn a_short_read_does_not_wait_for_memory() {
    let bytes = sound(9 * MB);
    let url = raw(move |_, request| match asked_range(request) {
        (0, end) => (part_of(&bytes, 0, end, ""), Then::Close),
        _ => (vec![], Then::Hang),
    })
    .await;
    let (media, key) = opened(&url);
    let media = Arc::new(media);
    media.read(1, &key, 0, Some(9)).await.unwrap();
    for _ in 0..8 {
        let (media, key) = (media.clone(), key.clone());
        tokio::spawn(async move { media.read(1, &key, 0, Some(8 * MB as u64 - 1)).await });
    }
    settle().await;
    let read = media.read(1, &key, 0, Some(9));
    let read = tokio::time::timeout(Duration::from_secs(20), read).await;
    assert!(read.expect("it does not wait").is_ok());
}

#[tokio::test]
async fn a_server_without_parts_is_asked_once() {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let url = raw(move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        (answer(206, "", b"ID3"), Then::Close)
    })
    .await;
    assert_eq!(first_read(&url).await.err(), Some(MediaError::NoRanges));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
}

/// Otherwise the first address could take it for its own tag that is out of date, and send all.
#[tokio::test]
async fn the_tag_of_the_last_place_is_not_for_the_first() {
    let server = MockServer::start().await;
    let file = File::new(sound(2 * CHUNK), Some("\"1\""));
    let (asked_first, asked_last) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let first = file.clone();
    let episode = move |request: &Request| match asked_first.fetch_add(1, Ordering::SeqCst) {
        0 => redirect_to("/old"),
        _ => first.respond(request),
    };
    route(&server, "/episode", episode).await;
    let old = move |request: &Request| match asked_last.fetch_add(1, Ordering::SeqCst) {
        0 => file.respond(request),
        _ => ResponseTemplate::new(403),
    };
    route(&server, "/old", old).await;
    let (media, key) = opened(&address(&server).join("/episode").unwrap());
    let end = 2 * CHUNK as u64 - 1;
    assert!(media.read(1, &key, 0, Some(end)).await.is_ok());
    let requests = server.received_requests().await.unwrap();
    let to_first = requests.iter().filter(|one| one.url.path() == "/episode");
    let has_tag: Vec<_> = to_first
        .map(|one| one.headers.contains_key("if-range"))
        .collect();
    assert_eq!(has_tag, [false, false]);
}

#[test]
fn a_part_is_printed_without_its_bytes() {
    let part = Part {
        mime: "audio/mpeg",
        start: 0,
        total: 9,
        bytes: b"secret".to_vec(),
    };
    let text = format!("{part:?}");
    assert!(
        text.contains("length: 6") && !text.contains("115"),
        "{text}"
    );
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

/// The bytes that a request asks for.
fn asked_range(request: &str) -> (usize, usize) {
    let request = request.to_lowercase();
    let mut lines = request.lines();
    range(lines.find_map(|line| line.strip_prefix("range: ")).unwrap())
}

/// An honest answer with a part of a file, and other headers.
fn part_of(file: &[u8], start: usize, end: usize, headers: &str) -> Vec<u8> {
    let (total, end) = (file.len(), end.min(file.len() - 1));
    let range = format!("Content-Range: bytes {start}-{end}/{total}\r\n{headers}");
    answer(206, &range, &file[start..=end])
}
