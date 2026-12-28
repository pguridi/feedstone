//! Serves sound and video as `feedstone-media://localhost/<load>/<article>/<episode or number>/<hash>`.
//! The load is a number from the command `next_media_load`. The number of a file is a position in
//! `ArticleView::media`, and the hash is that of its address: see `images.rs`. An address may hold a
//! secret, so it is in no answer: whoever asks for a file hears only that it is not there.

use feedstone_core::{
    media::{Item, Key, Media, MediaError, Part},
    pipeline::PipelineError,
};
use tauri::{
    AppHandle, Builder, Manager, Runtime,
    async_runtime::{spawn, spawn_blocking},
    http::{HeaderMap, Method, Request, Response, StatusCode, header},
    webview::PageLoadEvent,
};

use crate::{
    api::ErrorCode,
    backend::{Connection, backend},
    window::MAIN,
};

/// Adds the address scheme to the app.
pub fn serve<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    let builder = builder.on_page_load(|webview, page| {
        page_loads(webview.app_handle(), webview.label(), page.event());
    });
    builder.register_asynchronous_uri_scheme_protocol(
        "feedstone-media",
        |context, request, responder| {
            let app = context.app_handle().clone();
            let window = context.webview_label().to_owned();
            spawn(async move {
                responder.respond(respond(&app, &window, &request).await);
            });
        },
    )
}

/// A page that starts has no player yet, so what the one before it read ends.
fn page_loads<R: Runtime>(app: &AppHandle<R>, window: &str, event: PageLoadEvent) {
    if window == MAIN && matches!(event, PageLoadEvent::Started) {
        app.state::<Connection>().media.close_all();
    }
}

/// Answers with the part that was asked for. Otherwise it is empty.
async fn respond<R: Runtime>(
    app: &AppHandle<R>,
    window: &str,
    request: &Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let read = match requested(window, request) {
        Some((load, key)) => read(app, load, &key, range(request.headers())).await,
        None => Err(MediaError::NotOpen),
    };
    let answer = Response::builder()
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
        .header(header::CACHE_CONTROL, "no-store");
    let answer = match read {
        Ok(part) => answer
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, part.mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, content_range(&part))
            .body(part.bytes),
        Err(MediaError::OutOfRange) => answer
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .body(vec![]),
        Err(_) => answer.status(StatusCode::NOT_FOUND).body(vec![]),
    };
    answer.expect("every header is valid")
}

/// A part is never empty.
fn content_range(part: &Part) -> String {
    let end = part.start + part.bytes.len() as u64 - 1;
    format!("bytes {}-{end}/{}", part.start, part.total)
}

/// Reads from the file, and opens it when this is the first read of a new load. A file that is open needs
/// no store, so it plays on when its article changes.
async fn read<R: Runtime>(
    app: &AppHandle<R>,
    load: u64,
    key: &Key,
    (start, end): (u64, Option<u64>),
) -> Result<Part, MediaError> {
    let media = &app.state::<Connection>().media;
    let read = media.read(load, key, start, end).await;
    if !matches!(read, Err(MediaError::NotOpen)) {
        return read;
    }
    open(app, load, key.clone()).await?;
    media.read(load, key, start, end).await
}

async fn open<R: Runtime>(app: &AppHandle<R>, load: u64, key: Key) -> Result<(), MediaError> {
    let app = app.clone();
    // The store blocks.
    let open = spawn_blocking(move || {
        let backend = backend(&app).map_err(|_| MediaError::NotOpen)?;
        let (url, allowed) = backend.media(&key).ok_or(MediaError::NotOpen)?;
        let media = &app.state::<Connection>().media;
        media.open(load, key, url, allowed)
    });
    open.await.unwrap_or(Err(MediaError::NotOpen))
}

/// The load and the file that a request asks for. There is one way to write each address.
fn requested(window: &str, request: &Request<Vec<u8>>) -> Option<(u64, Key)> {
    let uri = request.uri();
    if window != MAIN || request.method() != Method::GET {
        return None;
    }
    let mut parts = uri.path().strip_prefix('/')?.split('/');
    let load: u64 = parts.next()?.parse().ok()?;
    let key = key_of(parts.next()?, parts.next()?, parts.next()?)?;
    let only = format!("feedstone-media://localhost/{load}/{}", path_of(&key));
    (uri.to_string() == only).then_some((load, key))
}

fn path_of(key: &Key) -> String {
    let item = match key.item {
        Item::Episode => "episode".to_owned(),
        Item::Block(number) => number.to_string(),
    };
    format!("{}/{item}/{:08x}", key.article, key.hash)
}

/// The file that the UI names, if it is written in the only way.
fn key_of(article: &str, item: &str, hash: &str) -> Option<Key> {
    let key = Key {
        article: article.parse().ok()?,
        item: match item {
            "episode" => Item::Episode,
            number => Item::Block(number.parse().ok()?),
        },
        hash: u32::from_str_radix(hash, 16).ok()?,
    };
    (path_of(&key) == format!("{article}/{item}/{hash}")).then_some(key)
}

/// The first and the last byte that are asked for. Whatever is not a single range with a start counts as
/// none, and is answered from the start of the file.
fn range(headers: &HeaderMap) -> (u64, Option<u64>) {
    let mut ranges = headers.get_all(header::RANGE).iter();
    let single = ranges.next().filter(|_| ranges.next().is_none());
    let range = single.and_then(|range| {
        let (start, end) = range
            .to_str()
            .ok()?
            .strip_prefix("bytes=")?
            .split_once('-')?;
        let start = digits(start)?;
        let end = match end {
            "" => None,
            end => Some(digits(end).filter(|end| *end >= start)?),
        };
        Some((start, end))
    });
    range.unwrap_or((0, None))
}

/// `parse` alone would take a sign too.
fn digits(text: &str) -> Option<u64> {
    let is_number = text.bytes().all(|c| c.is_ascii_digit());
    text.parse().ok().filter(|_| is_number)
}

/// Why a file that the UI names does not play. `None` when nothing is wrong.
pub fn problem(
    media: &Media,
    article: &str,
    item: &str,
    hash: &str,
) -> Result<Option<ErrorCode>, ErrorCode> {
    let key = key_of(article, item, hash).ok_or(ErrorCode::NotFound)?;
    Ok(media.problem(&key).and_then(code))
}

fn code(error: MediaError) -> Option<ErrorCode> {
    Some(match error {
        MediaError::NotOpen => ErrorCode::NotFound,
        // The user has chosen something else, so nothing is wrong.
        MediaError::Replaced => return None,
        MediaError::NoRanges => ErrorCode::NoRanges,
        MediaError::NotMedia | MediaError::OutOfRange => ErrorCode::NotMedia,
        MediaError::TooLarge => ErrorCode::TooLarge,
        MediaError::TooMuchTraffic => ErrorCode::TooSoon,
        MediaError::Changed => ErrorCode::Changed,
        MediaError::Fetch(error) => PipelineError::Fetch(error).into(),
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        fs,
        path::PathBuf,
        sync::{Arc, LazyLock},
        time::Duration,
    };

    use feedstone_core::{
        blocks::{Block, BlockKind, Inline},
        extract::metadata::Metadata,
        fetch::{FetchError, Fetcher},
        sources::Audio,
        store::{ContentSource, NewItem, NewPage, Saved},
    };
    use tauri::{
        App,
        http::HeaderValue,
        test::{MockRuntime, mock_builder},
    };
    use url::Url;
    use uuid::Uuid;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::{Options, UpdateOptions, backend::Backend, dialogs::Nobody, images::hash_of};

    /// Longer than what an answer without an end has.
    const LENGTH: usize = 1_200_000;

    /// An MP3 as far as anybody looks, in which no two places are alike.
    static SOUND: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let bytes = (0..LENGTH as u32).map(|n| (n.wrapping_mul(0x9e37_79b1) >> 24) as u8);
        [b"ID3\x04".to_vec(), bytes.skip(4).collect()].concat()
    });

    fn options(folder: PathBuf, fetcher: Fetcher) -> Options {
        Options {
            folder: Some(folder),
            fetcher,
            browser: Arc::new(|_| Ok(())),
            dialogs: Some(Arc::new(Nobody)),
            updates: UpdateOptions::new(Fetcher::new(HashSet::new())),
            refresh_wait: Duration::ZERO,
        }
    }

    /// Serves parts of these bytes.
    fn in_parts(bytes: &'static [u8]) -> impl Fn(&wiremock::Request) -> ResponseTemplate {
        move |request| {
            let range = request.headers["range"].to_str().unwrap();
            let (start, end) = range[6..].split_once('-').unwrap();
            let start: usize = start.parse().unwrap();
            let end = end.parse::<usize>().unwrap().min(bytes.len() - 1);
            let range = format!("bytes {start}-{end}/{}", bytes.len());
            ResponseTemplate::new(206)
                .insert_header("content-range", range)
                .set_body_bytes(&bytes[start..=end])
        }
    }

    struct Setup {
        folder: PathBuf,
        app: App<MockRuntime>,
        server: MockServer,
        feed: Uuid,
        article: Uuid,
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    impl Setup {
        /// An app that may reach the server, which has a good episode at `/episode?key=secret`.
        async fn new() -> Setup {
            Self::with(true).await
        }

        async fn with(reaches_server: bool) -> Setup {
            // A new one, because an earlier one may still be asked by the test before.
            let server = MockServer::builder().start().await;
            let place = ("127.0.0.1".to_owned(), server.address().port());
            let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
            let fetcher = Fetcher::new(HashSet::from_iter(reaches_server.then_some(place)));
            let options = options(folder.clone(), fetcher);
            let app = crate::build(mock_builder(), options).unwrap();
            let store = &backend(app.handle()).unwrap().store;
            // The app looks for work when it starts. This address is refused, so nothing is asked.
            let address = "http://127.0.0.1:1/a".parse().unwrap();
            let feed = store.add_feed(&address, "A", None).unwrap();
            let mut setup = Setup {
                folder,
                app,
                server,
                feed,
                article: Uuid::nil(),
            };
            setup.serve("/episode", in_parts(&SOUND)).await;
            setup.serve("/block", in_parts(&SOUND)).await;
            setup.article = setup.save(feed, "a", "/episode?key=secret", &["/block"]);
            setup
        }

        fn backend(&self) -> Arc<Backend> {
            backend(self.app.handle()).unwrap()
        }

        fn media(&self) -> Arc<Media> {
            self.app.state::<Connection>().media.clone()
        }

        fn url(&self, at: &str) -> Url {
            self.server.uri().parse::<Url>().unwrap().join(at).unwrap()
        }

        async fn serve(&self, at: &str, answer: impl wiremock::Respond + 'static) {
            let mock = Mock::given(path(at)).respond_with(answer);
            mock.mount(&self.server).await;
        }

        fn sounds(&self, blocks: &[&str]) -> Vec<Block> {
            let sound = |at: &&str| BlockKind::Audio { src: self.url(at) };
            let kinds = blocks.iter().map(sound);
            kinds.map(|kind| Block { id: 0, kind }).collect()
        }

        /// Saves an entry with an episode and blocks of sound.
        fn save(&self, feed_id: Uuid, key: &str, episode: &str, blocks: &[&str]) -> Uuid {
            let item = self.item(feed_id, key, episode, blocks);
            match self.backend().store.save_item(item).unwrap() {
                Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
                Saved::LeftOut => panic!("it fits"),
            }
        }

        fn item(&self, feed_id: Uuid, key: &str, episode: &str, blocks: &[&str]) -> NewItem {
            NewItem {
                feed_id,
                item_key: key.into(),
                link: Some(format!("https://a.example/{key}").parse().unwrap()),
                metadata: Metadata::default(),
                tags: vec![],
                blocks: self.sounds(blocks),
                text: episode.to_owned() + &blocks.concat(),
                is_excerpt: false,
                lacks_pictures: false,
                discussion: None,
                points: None,
                audio: Some(Audio {
                    url: self.url(episode),
                    seconds: None,
                }),
                origin: Some("https://a.example/".parse().unwrap()),
            }
        }

        fn hash(&self, at: &str) -> String {
            format!("{:08x}", hash_of(self.url(at).as_str()))
        }

        /// The end of an address for the episode, as the UI builds it.
        fn episode(&self) -> String {
            self.file("episode", "/episode?key=secret")
        }

        fn file(&self, item: &str, at: &str) -> String {
            format!("{}/{item}/{}", self.article, self.hash(at))
        }

        /// Asks for a part as the main window does.
        async fn get(&self, load: impl ToString, file: &str, range: &str) -> Response<Vec<u8>> {
            let uri = at(&format!("{}/{file}", load.to_string()));
            self.ask("main", Method::GET, &uri, &[range]).await
        }

        async fn ask(
            &self,
            window: &str,
            method: Method,
            uri: &str,
            ranges: &[impl AsRef<[u8]>],
        ) -> Response<Vec<u8>> {
            let mut request = Request::builder().method(method).uri(uri);
            for range in ranges {
                let range = HeaderValue::from_bytes(range.as_ref()).unwrap();
                request = request.header("range", range);
            }
            let request = request.body(vec![]).unwrap();
            let answer = respond(self.app.handle(), window, &request).await;
            assert_harmless(&answer);
            let shown = format!("{:?}", answer.headers());
            assert!(!shown.contains("secret") && !shown.contains("127.0.0.1"));
            answer
        }

        async fn requests(&self) -> usize {
            self.server.received_requests().await.unwrap().len()
        }

        fn problem(&self, file: &str) -> Option<ErrorCode> {
            let parts: Vec<_> = file.split('/').collect();
            problem(&self.media(), parts[0], parts[1], parts[2]).unwrap()
        }
    }

    fn paragraph(text: &str) -> Block {
        let text = vec![Inline::Text(text.into())];
        Block {
            id: 0,
            kind: BlockKind::Paragraph { text },
        }
    }

    fn at(path: &str) -> String {
        format!("feedstone-media://localhost/{path}")
    }

    fn assert_harmless(response: &Response<Vec<u8>>) {
        let header = |name: &str| response.headers()[name].to_str().unwrap();
        assert_eq!(header("x-content-type-options"), "nosniff");
        assert_eq!(header("content-security-policy"), "default-src 'none'");
        assert_eq!(header("cache-control"), "no-store");
        // With this header a script could read the bytes.
        let cors = "access-control-allow-origin";
        assert!(!response.headers().contains_key(cors));
    }

    #[track_caller]
    fn assert_empty(response: &Response<Vec<u8>>, status: u16, what: &str) {
        assert_eq!(response.status(), status, "{what}");
        assert!(response.body().is_empty(), "{what}");
        for name in ["content-type", "content-range"] {
            assert!(!response.headers().contains_key(name), "{what}");
        }
    }

    #[track_caller]
    fn assert_part(response: &Response<Vec<u8>>, start: usize, end: usize, what: &str) {
        assert_eq!(response.status(), 206, "{what}");
        let range = format!("bytes {start}-{end}/{LENGTH}");
        assert_eq!(
            response.headers()["content-range"],
            range.as_str(),
            "{what}"
        );
        assert_eq!(response.headers()["accept-ranges"], "bytes");
        assert_eq!(response.headers()["content-type"], "audio/mpeg");
        assert!(*response.body() == SOUND[start..=end], "{what}");
    }

    #[tokio::test]
    async fn an_episode_and_a_block_are_served_in_parts() {
        let setup = Setup::new().await;
        for file in [setup.episode(), setup.file("0", "/block")] {
            let load = setup.media().next_load();
            let get = async |range| setup.get(load, &file, range).await;
            assert_part(&get("bytes=0-1").await, 0, 1, "the start");
            assert_part(
                &get("bytes=600000-700000").await,
                600_000,
                700_000,
                "the middle",
            );
            assert_part(
                &get("bytes=1199990-").await,
                1_199_990,
                LENGTH - 1,
                "the end",
            );
            let past = "bytes=1199990-99999999";
            assert_part(&get(past).await, 1_199_990, LENGTH - 1, "past the end");
            assert_eq!(setup.problem(&file), None);
            assert_empty(&get("bytes=1200000-").await, 416, "after the end");
            assert_eq!(setup.problem(&file), Some(ErrorCode::NotMedia));
        }
    }

    #[tokio::test]
    async fn a_hostile_range_counts_as_none() {
        let setup = Setup::new().await;
        let load = setup.media().next_load();
        let uri = at(&format!("{load}/{}", setup.episode()));
        let many = format!("bytes={}", "0-1,".repeat(10_000));
        let long = format!("bytes=0-{}", "9".repeat(30));
        let cases: [&[&[u8]]; 20] = [
            &[],
            &[b"bytes=2-3", b"bytes=4-5"],
            &[b"bytes=2-3,4-5"],
            &[b"bytes=2-3, "],
            &[many.as_bytes()],
            &[long.as_bytes()],
            &[b"bytes=999999999999999999999999999999-"],
            &[b"bytes=-5"],
            &[b"bytes=-"],
            &[b"bytes=5-1"],
            &[b"bytes=+5-+9"],
            &[b"bytes=5--9"],
            &[b"bytes= 5-9"],
            &[b"bytes=5-9 "],
            &[b"bytes=5"],
            &[b"bytes=0x5-0x9"],
            &[b"items=5-9"],
            &[b"bytes=5-\xff"],
            &["bytes=\u{665}-\u{669}".as_bytes()],
            &[b""],
        ];
        for ranges in cases {
            let answer = setup.ask("main", Method::GET, &uri, ranges).await;
            let what = ranges.concat();
            let what = what.escape_ascii().to_string();
            assert_part(&answer, 0, (1 << 20) - 1, &what[..what.len().min(80)]);
        }
        // The largest number there is.
        let last = format!("bytes={}-", u64::MAX);
        assert_empty(&setup.get(load, &setup.episode(), &last).await, 416, &last);
        let all = format!("bytes=0-{}", u64::MAX);
        assert_part(
            &setup.get(load, &setup.episode(), &all).await,
            0,
            LENGTH - 1,
            &all,
        );
    }

    #[tokio::test]
    async fn everything_else_gives_an_empty_404() {
        let setup = Setup::new().await;
        let load = setup.media().next_load();
        let id = setup.article;
        let good = setup.episode();
        let hash = good.rsplit('/').next().unwrap();
        let block = setup.hash("/block");
        let upper = id.to_string().to_uppercase();
        for path in [
            // Another file than when the UI got the article.
            format!("{load}/{}", setup.file("episode", "/old")),
            format!("{load}/{}", setup.file("0", "/episode?key=secret")),
            format!("{load}/{}", setup.file("episode", "/block")),
            format!("{load}/{id}/1/{block}"),
            format!("{load}/{id}/00/{block}"),
            format!("{load}/{id}/+0/{block}"),
            format!("{load}/{id}/-1/{block}"),
            format!("{load}/{id}/99999999999999999999999999/{block}"),
            format!("{load}/{id}/Episode/{hash}"),
            format!("{load}/{id}/episode/+{hash}"),
            format!("{load}/{id}/episode/0{hash}"),
            format!("{load}/{id}/episode/{hash}/"),
            format!("{load}/{id}/episode/{hash}/x"),
            format!("{load}/{id}/episode/{hash}?x"),
            format!("{load}/{id}/episode/"),
            format!("{load}/{id}/episode"),
            format!("{load}/{id}"),
            format!("{load}/"),
            format!("{load}"),
            format!("/{load}/{good}"),
            format!("{load}//{good}"),
            format!("{load}/../{load}/{good}"),
            format!("{load}/{id}/..%2Fepisode/{hash}"),
            format!("{load}/{upper}/episode/{hash}"),
            format!("{load}/{}/episode/{hash}", id.simple()),
            format!("{load}/{}/episode/{hash}", Uuid::now_v7()),
            format!("{load}/{}", setup.url("/episode?key=secret")),
            // Numbers of a load that nobody gave out.
            format!("/{good}"),
            good.clone(),
            format!("-1/{good}"),
            format!("+{load}/{good}"),
            format!("0{load}/{good}"),
            format!("0/{good}"),
            format!("{}/{good}", load + 1),
            format!("{}/{good}", u64::MAX),
            format!("{}/{good}", "9".repeat(30)),
            "../../feedstone.db".into(),
            "etc/passwd".into(),
            String::new(),
        ] {
            let uri = at(&path);
            let answer = setup.ask("main", Method::GET, &uri, &["bytes=0-1"]);
            assert_empty(&answer.await, 404, &path);
        }
        for uri in [
            format!("feedstone-media://evil.example/{load}/{good}"),
            format!("feedstone-media://localhost:80/{load}/{good}"),
            format!("feedstone-media://a@localhost/{load}/{good}"),
            format!("feedstone-image://localhost/{load}/{good}"),
            format!("http://feedstone-media.localhost/{load}/{good}"),
        ] {
            let answer = setup.ask("main", Method::GET, &uri, &["bytes=0-1"]);
            assert_empty(&answer.await, 404, &uri);
        }
        assert_eq!(setup.requests().await, 0);
        // None of them harmed the load.
        let answer = setup.get(load, &good, "bytes=0-1").await;
        assert_part(&answer, 0, 1, "the good one");
    }

    #[tokio::test]
    async fn only_the_main_window_gets_media_and_only_by_reading() {
        let setup = Setup::new().await;
        let load = setup.media().next_load();
        let uri = at(&format!("{load}/{}", setup.episode()));
        for (window, method) in [
            ("other", Method::GET),
            ("", Method::GET),
            ("Main", Method::GET),
            ("main", Method::POST),
            ("main", Method::HEAD),
            ("main", Method::OPTIONS),
        ] {
            let answer = setup.ask(window, method, &uri, &["bytes=0-1"]).await;
            assert_empty(&answer, 404, window);
        }
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn a_late_request_of_an_older_load_opens_nothing() {
        let setup = Setup::new().await;
        let media = setup.media();
        let (episode, block) = (setup.episode(), setup.file("0", "/block"));
        let [first, second, third] = [0; 3].map(|_| media.next_load());
        assert_part(
            &setup.get(second, &episode, "bytes=0-1").await,
            0,
            1,
            "second",
        );
        let requests = setup.requests().await;
        // One that never opened its file, and one that names another file for the load that is open.
        assert_empty(&setup.get(first, &block, "bytes=0-1").await, 404, "first");
        assert_empty(
            &setup.get(second, &block, "bytes=0-1").await,
            404,
            "another",
        );
        assert_part(
            &setup.get(second, &episode, "bytes=2-3").await,
            2,
            3,
            "it goes on",
        );
        assert_eq!(setup.requests().await, requests);

        assert_part(&setup.get(third, &block, "bytes=0-1").await, 0, 1, "third");
        assert_empty(
            &setup.get(second, &episode, "bytes=0-1").await,
            404,
            "replaced",
        );
        assert_eq!(setup.problem(&block), None);
        media.close(third);
        assert_empty(&setup.get(third, &block, "bytes=0-1").await, 404, "closed");
        assert_eq!(setup.problem(&block), None);
    }

    #[tokio::test]
    async fn closing_a_load_that_nobody_gave_out_changes_nothing() {
        let setup = Setup::new().await;
        let close = |load| crate::commands::close_media(setup.app.state(), load);
        let episode = setup.episode();
        let load = setup.media().next_load();
        assert_part(&setup.get(load, &episode, "bytes=0-1").await, 0, 1, "open");
        for wrong in [0, load + 1, (1 << 53) - 1] {
            assert_eq!(close(wrong), Ok(()));
        }
        assert_eq!(close(u64::MAX), Err(ErrorCode::NotFound));
        assert_part(
            &setup.get(load, &episode, "bytes=2-3").await,
            2,
            3,
            "still open",
        );
        let next = setup.media().next_load();
        assert_part(
            &setup.get(next, &episode, "bytes=0-1").await,
            0,
            1,
            "the next",
        );
        assert_eq!(close(load), Ok(()));
        assert_part(
            &setup.get(next, &episode, "bytes=2-3").await,
            2,
            3,
            "a late close",
        );
        assert_eq!(close(next), Ok(()));
        assert_empty(&setup.get(next, &episode, "bytes=0-1").await, 404, "closed");
    }

    #[tokio::test]
    async fn a_page_that_starts_ends_all_loads() {
        let setup = Setup::new().await;
        let episode = setup.episode();
        let [open, given] = [0; 2].map(|_| setup.media().next_load());
        let app = setup.app.handle();
        assert_part(&setup.get(open, &episode, "bytes=0-1").await, 0, 1, "open");
        page_loads(app, "other", PageLoadEvent::Started);
        page_loads(app, "main", PageLoadEvent::Finished);
        assert_part(&setup.get(open, &episode, "bytes=2-3").await, 2, 3, "on");
        page_loads(app, "main", PageLoadEvent::Started);
        for load in [open, given] {
            assert_empty(&setup.get(load, &episode, "bytes=0-1").await, 404, "old");
        }
        let next = setup.media().next_load();
        assert_part(&setup.get(next, &episode, "bytes=0-1").await, 0, 1, "new");
    }

    /// Also many that all find the file closed.
    #[tokio::test]
    async fn requests_that_come_together_open_the_file_once() {
        let setup = Setup::new().await;
        let load = setup.media().next_load();
        let episode = setup.episode();
        let mut asked = tokio::task::JoinSet::new();
        for _ in 0..200 {
            let app = setup.app.handle().clone();
            let request = Request::builder()
                .uri(at(&format!("{load}/{episode}")))
                .header("range", "bytes=10-20")
                .body(vec![])
                .unwrap();
            asked.spawn(async move { respond(&app, "main", &request).await });
        }
        for answer in asked.join_all().await {
            assert_part(&answer, 10, 20, "all of them");
        }
        // The first chunk, and one ahead.
        assert!(setup.requests().await <= 2);
    }

    #[tokio::test]
    async fn an_article_that_changes_does_not_stop_what_plays() {
        let setup = Setup::new().await;
        let media = setup.media();
        let old = setup.episode();
        let load = media.next_load();
        assert_part(&setup.get(load, &old, "bytes=0-1").await, 0, 1, "before");
        setup.serve("/new", in_parts(&SOUND)).await;
        assert_eq!(setup.save(setup.feed, "a", "/new", &[]), setup.article);
        let answer = setup.get(load, &old, "bytes=1100000-1100001").await;
        assert_part(&answer, 1_100_000, 1_100_001, "it goes on");

        // The UI still has the old article.
        let load = media.next_load();
        assert_empty(&setup.get(load, &old, "bytes=0-1").await, 404, "old");
        assert_eq!(setup.problem(&old), Some(ErrorCode::NotFound));
        let new = setup.file("episode", "/new");
        assert_part(&setup.get(load, &new, "bytes=0-1").await, 0, 1, "new");
        assert_eq!(setup.problem(&new), None);
    }

    /// The user allowed the place for one feed, and not for others, or for what a page names.
    #[tokio::test]
    async fn a_private_host_is_only_for_the_feed_that_it_was_allowed_for() {
        let setup = Setup::with(false).await;
        let media = setup.media();
        let store = &setup.backend().store;
        let try_it = async |file: String| {
            let answer = setup.get(media.next_load(), &file, "bytes=0-1").await;
            let problem = setup.problem(&file);
            assert_eq!(answer.status() == 206, problem.is_none());
            problem
        };
        let blocked = Some(ErrorCode::BlockedAddress);
        let block = || setup.file("0", "/block");
        assert_eq!(try_it(setup.episode()).await, blocked);
        assert_eq!(try_it(block()).await, blocked);
        assert_eq!(setup.requests().await, 0);

        let port = setup.server.address().port();
        store.allow_host(setup.feed, "127.0.0.1", port).unwrap();
        assert_eq!(try_it(setup.episode()).await, None);
        assert_eq!(try_it(block()).await, None);

        let other = "http://127.0.0.1:1/b".parse().unwrap();
        let other = store.add_feed(&other, "B", None).unwrap();
        let other = setup.save(other, "b", "/episode?key=secret", &["/block"]);
        for file in [setup.episode(), block()] {
            let file = file.replace(&setup.article.to_string(), &other.to_string());
            assert_eq!(try_it(file).await, blocked);
        }

        let article = store.article(setup.article).unwrap().unwrap();
        let page = NewPage {
            loaded_for: article.feed_version,
            final_url: "https://a.example/a".parse().unwrap(),
            metadata: Metadata::default(),
            tags: vec![],
            blocks: setup.sounds(&["/block", "/episode"]),
            text: "A longer text than that of the feed".into(),
        };
        store.save_page(setup.article, page).unwrap();
        let shown = store.article(setup.article).unwrap().unwrap();
        assert_eq!(shown.blocks.len(), 2, "the page is shown");
        assert_eq!(try_it(block()).await, blocked);
        assert_eq!(try_it(setup.episode()).await, None);
    }

    /// Its sounds stand in the same list as those of the feed that is shown.
    #[tokio::test]
    async fn a_comment_does_not_use_the_private_host_of_the_feed_that_is_shown() {
        let setup = Setup::with(false).await;
        let store = &setup.backend().store;
        let port = setup.server.address().port();
        store.allow_host(setup.feed, "127.0.0.1", port).unwrap();
        let other = "http://127.0.0.1:1/b".parse().unwrap();
        let other = store.add_feed(&other, "B", None).unwrap();
        let words = "I took that ferry as a child, and nobody told me that the light was gone.";
        let mut blocks = setup.sounds(&["/episode"]);
        blocks.insert(0, paragraph(words));
        let comment = NewItem {
            blocks,
            text: words.into(),
            audio: None,
            origin: Some("https://blog.example/".parse().unwrap()),
            ..setup.item(other, "a", "/episode", &[])
        };
        store.save_item(comment).unwrap();
        let shown = store.article(setup.article).unwrap().unwrap();
        assert_eq!(shown.content_source, ContentSource::Feed);
        assert!(shown.comment.is_some());

        let file = setup.file("1", "/episode");
        let load = setup.media().next_load();
        assert_empty(&setup.get(load, &file, "bytes=0-1").await, 404, "comment");
        assert_eq!(setup.problem(&file), Some(ErrorCode::BlockedAddress));
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn the_ui_hears_why_a_file_does_not_play() {
        let setup = Setup::new().await;
        let part = |total: &str, start: &[u8]| {
            // As much as is asked for at a time.
            let mut bytes = start.to_vec();
            bytes.resize(512 * 1024, 0);
            ResponseTemplate::new(206)
                .insert_header("content-range", format!("bytes 0-524287/{total}"))
                .set_body_bytes(bytes)
        };
        let answers = [
            (
                ResponseTemplate::new(200).set_body_bytes(b"ID3\x04"),
                ErrorCode::NoRanges,
            ),
            (part("524288", b"<htm"), ErrorCode::NotMedia),
            (part("9999999999", b"ID3\x04"), ErrorCode::TooLarge),
            (ResponseTemplate::new(404), ErrorCode::NotFound),
            (ResponseTemplate::new(403), ErrorCode::Refused),
            (ResponseTemplate::new(500), ErrorCode::Server),
            (
                ResponseTemplate::new(302).insert_header("location", "http://10.0.0.1/"),
                ErrorCode::BlockedAddress,
            ),
        ];
        for (number, (answer, expected)) in answers.into_iter().enumerate() {
            let place = format!("/bad{number}");
            setup.serve(&place, answer).await;
            setup.save(setup.feed, "a", &place, &[]);
            let file = setup.file("episode", &place);
            let answer = setup
                .get(setup.media().next_load(), &file, "bytes=0-1")
                .await;
            assert_empty(&answer, 404, &place);
            assert_eq!(setup.problem(&file), Some(expected));
        }
        // An entry may name anything as a block.
        let store = &setup.backend().store;
        for address in [
            "file:///etc/passwd",
            "data:audio/mpeg,ID3",
            "http://169.254.169.254/",
        ] {
            let id = setup.save(setup.feed, "a", "/episode", &[address]);
            assert_eq!(store.article(id).unwrap().unwrap().blocks.len(), 1);
            let file = setup.file("0", address);
            let answer = setup
                .get(setup.media().next_load(), &file, "bytes=0-1")
                .await;
            assert_empty(&answer, 404, address);
            let problem = setup.problem(&file).unwrap();
            let expected = [ErrorCode::InvalidLink, ErrorCode::BlockedAddress];
            assert!(expected.contains(&problem), "{address}");
        }
    }

    #[test]
    fn each_reason_has_a_code() {
        for (error, expected) in [
            (MediaError::NotOpen, Some(ErrorCode::NotFound)),
            (MediaError::Replaced, None),
            (MediaError::NoRanges, Some(ErrorCode::NoRanges)),
            (MediaError::NotMedia, Some(ErrorCode::NotMedia)),
            (MediaError::TooLarge, Some(ErrorCode::TooLarge)),
            (MediaError::TooMuchTraffic, Some(ErrorCode::TooSoon)),
            (MediaError::OutOfRange, Some(ErrorCode::NotMedia)),
            (MediaError::Changed, Some(ErrorCode::Changed)),
            (
                MediaError::Fetch(FetchError::Timeout),
                Some(ErrorCode::Timeout),
            ),
            (
                MediaError::Fetch(FetchError::Network),
                Some(ErrorCode::Network),
            ),
        ] {
            assert_eq!(code(error), expected, "{error:?}");
        }
    }

    #[test]
    fn a_problem_is_only_told_for_a_file_that_is_named_well() {
        let media = Media::new(Arc::new(Fetcher::new(HashSet::new())));
        let id = Uuid::now_v7().to_string();
        let good = problem(&media, &id, "episode", "0a1b2c3d");
        assert_eq!(good, Ok(None));
        for (article, item, hash) in [
            ("", "episode", "0a1b2c3d"),
            ("x", "episode", "0a1b2c3d"),
            (&id, "", "0a1b2c3d"),
            (&id, "-1", "0a1b2c3d"),
            (&id, "01", "0a1b2c3d"),
            (&id, "episode/0", "0a1b2c3d"),
            (&id, "episode", "0A1B2C3D"),
            (&id, "episode", "a1b2c3d"),
            (&id, "episode", "https://a.example/?key=secret"),
        ] {
            let answer = problem(&media, article, item, hash);
            assert_eq!(answer, Err(ErrorCode::NotFound), "{article} {item} {hash}");
        }
    }

    /// The window is there before the store, and the store may never open.
    #[tokio::test]
    async fn without_a_store_there_is_no_media() {
        let setup = Setup::new().await;
        let folder = setup.folder.join("file");
        fs::write(&folder, "").unwrap();
        let options = options(folder, Fetcher::new(HashSet::new()));
        let app = crate::build(mock_builder(), options).unwrap();
        let load = app.state::<Connection>().media.next_load();
        let request = Request::builder().uri(at(&format!("{load}/{}", setup.episode())));
        let request = request.body(vec![]).unwrap();
        let answer = respond(app.handle(), "main", &request).await;
        assert_empty(&answer, 404, "no store");
    }
}
