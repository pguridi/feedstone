//! The image cache: what it accepts, how it fetches, and how long it keeps files.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use feedstone_core::extract::metadata::Metadata;
use feedstone_core::fetch::{FetchError, Fetcher};
use feedstone_core::images::{ImageError, Images};
use feedstone_core::store::{NewItem, Saved, Store};
use jiff::{SignedDuration, Timestamp};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A cache in its own folder, which is removed afterwards, and a server it may reach.
struct Cache {
    folder: PathBuf,
    store: Arc<Store>,
    images: Images,
    server: MockServer,
    feed: Uuid,
}

impl Cache {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let port = server.address().port();
        Self::reaching(server, port)
    }

    fn reaching(server: MockServer, port: u16) -> Self {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        fs::create_dir(&folder).unwrap();
        let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
        let feed = Url::parse("https://a.example/feed").unwrap();
        let feed = store.add_feed(&feed, "A", None).unwrap();
        let fetcher = Fetcher::new(HashSet::from([("127.0.0.1".to_owned(), port)]));
        let images = Images::new(folder.join("images"), store.clone(), Arc::new(fetcher));
        Cache {
            folder,
            store,
            images,
            server,
            feed,
        }
    }

    fn article(&self, key: &str) -> Uuid {
        let item = NewItem {
            feed_id: self.feed,
            item_key: key.into(),
            link: None,
            metadata: Metadata::default(),
            tags: vec![],
            blocks: vec![],
            text: String::new(),
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: None,
            origin: None,
        };
        let Saved::Created(id) = self.store.save_item(item).unwrap() else {
            panic!("expected a new article");
        };
        id
    }

    /// Makes the server answer at `at`, and returns the address.
    async fn serve(&self, at: &str, body: &[u8]) -> Url {
        // A wrong type on purpose: only the bytes count.
        let response = ResponseTemplate::new(200).set_body_raw(body, "text/html");
        self.answer(at, response).await
    }

    async fn answer(&self, at: &str, response: ResponseTemplate) -> Url {
        Mock::given(path(at))
            .respond_with(response)
            .mount(&self.server)
            .await;
        Url::parse(&format!("{}{at}", self.server.uri())).unwrap()
    }

    /// How often the server was asked for something.
    async fn requests(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    async fn error(&self, article: Uuid, src: &Url) -> Option<ImageError> {
        self.images.get(article, src).await.err()
    }

    fn files(&self) -> Vec<PathBuf> {
        let Ok(files) = fs::read_dir(self.folder.join("images")) else {
            return vec![];
        };
        files.map(|file| file.unwrap().path()).collect()
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn in_days(days: i64) -> Timestamp {
    Timestamp::now() + SignedDuration::from_hours(24 * days)
}

// The start of each kind of image, with its size.

fn png(width: u32, height: u32) -> Vec<u8> {
    let (width, height) = (width.to_be_bytes(), height.to_be_bytes());
    [
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
        &width[..],
        &height,
        b"\x08\x06\0\0\0",
    ]
    .concat()
}

fn gif(width: u16, height: u16) -> Vec<u8> {
    [
        b"GIF89a",
        &width.to_le_bytes()[..],
        &height.to_le_bytes(),
        b"\0\0\0;",
    ]
    .concat()
}

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let start = b"\xff\xd8\xff\xe0\x00\x04ab\xff\xff\xdb\x00\x03c\xff\xc2\x00\x11\x08";
    [
        start,
        &height.to_be_bytes()[..],
        &width.to_be_bytes(),
        b"\x03rest",
    ]
    .concat()
}

fn webp(kind: &[u8; 4], rest: &[u8]) -> Vec<u8> {
    [b"RIFF\x40\0\0\0WEBP", &kind[..], b"\x20\0\0\0", rest].concat()
}

fn webp_lossy(width: u16, height: u16) -> Vec<u8> {
    let size = [width.to_le_bytes(), height.to_le_bytes()].concat();
    webp(b"VP8 ", &[b"\0\0\0\x9d\x01\x2a", &size[..]].concat())
}

fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
    let size = (width - 1) | (height - 1) << 14;
    webp(b"VP8L", &[b"\x2f", &size.to_le_bytes()[..]].concat())
}

fn webp_extended(width: u32, height: u32) -> Vec<u8> {
    let (width, height) = ((width - 1).to_le_bytes(), (height - 1).to_le_bytes());
    webp(b"VP8X", &[b"\0\0\0\0", &width[..3], &height[..3]].concat())
}

fn ispe(width: u32, height: u32) -> Vec<u8> {
    let (width, height) = (width.to_be_bytes(), height.to_be_bytes());
    [b"\0\0\0\x14ispe\0\0\0\0", &width[..], &height].concat()
}

fn avif(brands: &[u8], boxes: &[u8]) -> Vec<u8> {
    let size = (12 + brands.len() as u32).to_be_bytes();
    // The first brand is the main one, and a version follows it.
    [
        &size[..],
        b"ftyp",
        &brands[..4],
        b"\0\0\0\0",
        &brands[4..],
        boxes,
    ]
    .concat()
}

#[tokio::test]
async fn the_five_kinds_of_image_are_recognised_by_their_bytes() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let kinds = [
        ("image/png", png(20, 10)),
        ("image/gif", gif(20, 10)),
        ("image/jpeg", jpeg(20, 10)),
        ("image/webp", webp_lossy(20, 10)),
        ("image/webp", webp_lossless(20, 10)),
        ("image/webp", webp_extended(20, 10)),
        ("image/avif", avif(b"avifmif1", &ispe(20, 10))),
        ("image/avif", avif(b"mif1miafavif", &ispe(20, 10))),
    ];
    for (n, (mime, bytes)) in kinds.into_iter().enumerate() {
        let src = cache.serve(&format!("/{n}.txt"), &bytes).await;
        let image = cache.images.get(article, &src).await.unwrap();
        assert_eq!((image.mime, &image.bytes[..]), (mime, &bytes[..]), "{n}");
    }
}

#[tokio::test]
async fn everything_else_is_refused_whatever_its_name() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let files: [&[u8]; 15] = [
        b"",
        b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>",
        b"<?xml version='1.0'?><svg/>",
        b"<!doctype html><script>alert(1)</script>",
        b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0",
        b"II*\0\x08\0\0\0",
        b"\0\0\x01\0\x01\0\x10\x10\0\0",
        // A whole icon file, which only the lists of feeds take.
        b"\0\0\x01\0\x01\0\x10\x10\0\0\x01\0\x20\0\x01\0\0\0\x16\0\0\0a",
        b"%PDF-1.7",
        // Cut off before the size.
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0",
        b"GIF89a\x01",
        b"\xff\xd8\xff\xe0\xff\xff",
        // A length that would step backwards.
        b"\xff\xd8\xff\xe0\0\0\xff\xe0\0\0",
        b"RIFF\x40\0\0\0WAVEfmt ",
        b"RIFF\x40\0\0\0WEBPVP8Z\0\0\0\0aaaaaaaaaaaaaaaa",
    ];
    for (n, bytes) in files.into_iter().enumerate() {
        let src = cache.serve(&format!("/{n}.png"), bytes).await;
        let error = cache.error(article, &src).await;
        assert_eq!(error, Some(ImageError::NotAccepted), "{n}");
    }
    let heic = cache
        .serve("/a.heic", &avif(b"heicmif1", &ispe(20, 10)))
        .await;
    let error = cache.error(article, &heic).await;
    assert_eq!(error, Some(ImageError::NotAccepted));
    assert!(cache.files().is_empty());
}

#[tokio::test]
async fn tracking_pixels_and_enormous_images_are_dropped() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let two_sizes = [ispe(20, 10), ispe(50_000, 50_000)].concat();
    // Its box says it is long, but a reader that skips only the usual length misses the next size.
    let hidden = [
        &ispe(20, 10)[..],
        b"\0\0\0\x20irot\0",
        &[0; 23],
        &ispe(50_000, 50_000),
    ]
    .concat();
    let refused = [
        png(1, 1),
        gif(1, 1),
        png(0, 10),
        gif(10, 0),
        png(u32::MAX, u32::MAX),
        png(10_001, 5_000),
        gif(u16::MAX, u16::MAX),
        jpeg(u16::MAX, u16::MAX),
        webp_lossless(16_384, 16_384),
        webp_extended(1 << 24, 1 << 24),
        avif(b"avif", &two_sizes),
        avif(b"avif", &hidden),
        avif(b"avif", b""),
    ];
    for (n, bytes) in refused.iter().enumerate() {
        let src = cache.serve(&format!("/{n}"), bytes).await;
        let error = cache.error(article, &src).await;
        assert_eq!(error, Some(ImageError::NotAccepted), "{n}");
    }
    let large = cache.serve("/large", &png(10_000, 5_000)).await;
    assert_eq!(cache.error(article, &large).await, None);
}

#[tokio::test]
async fn more_than_10_mb_is_refused() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let mut bytes = png(20, 10);
    bytes.resize(10_000_000, 0);
    let fits = cache.serve("/fits", &bytes).await;
    assert_eq!(cache.error(article, &fits).await, None);
    bytes.push(0);
    let large = cache.serve("/large", &bytes).await;
    let error = cache.error(article, &large).await;
    assert_eq!(error, Some(ImageError::Fetch(FetchError::TooLarge)));
}

#[tokio::test]
async fn private_addresses_and_error_pages_give_no_image() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let away = ResponseTemplate::new(302).insert_header("location", "http://10.0.0.1/a.png");
    let away = cache.answer("/away", away).await;
    for src in [
        "http://192.168.1.1/a.png",
        "http://localhost/a.png",
        away.as_str(),
    ] {
        let error = cache.error(article, &Url::parse(src).unwrap()).await;
        let expected = ImageError::Fetch(FetchError::BlockedAddress);
        assert_eq!(error, Some(expected), "{src}");
    }
    let file = Url::parse("file:///etc/passwd").unwrap();
    let error = cache.error(article, &file).await;
    assert_eq!(error, Some(ImageError::Fetch(FetchError::BadScheme)));

    let missing = ResponseTemplate::new(404).set_body_bytes(png(20, 10));
    let missing = cache.answer("/missing", missing).await;
    let error = cache.error(article, &missing).await;
    assert_eq!(error, Some(ImageError::Fetch(FetchError::Status(404))));
}

#[tokio::test]
async fn an_image_is_fetched_once_and_then_read_from_disk() {
    let cache = Cache::new().await;
    let (a, b) = (cache.article("a"), cache.article("b"));
    let src = cache.serve("/..%2F..%2Fsecret.png", &png(20, 10)).await;
    for article in [a, a, b] {
        cache.images.get(article, &src).await.unwrap();
    }
    assert_eq!(cache.requests().await, 1);

    // The name says nothing about the address.
    let files = cache.files();
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().unwrap().to_str().unwrap();
    assert_eq!(name.len(), 64);
    assert!(name.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

#[tokio::test]
async fn a_missing_or_damaged_file_is_fetched_again() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let src = cache.serve("/a.png", &png(20, 10)).await;
    cache.images.get(article, &src).await.unwrap();
    let file = cache.files().remove(0);

    fs::remove_file(&file).unwrap();
    cache.images.get(article, &src).await.unwrap();
    fs::write(&file, "<script>alert(1)</script>").unwrap();
    let image = cache.images.get(article, &src).await.unwrap();
    assert_eq!(image.bytes[..], png(20, 10));
    assert_eq!(cache.requests().await, 3);
}

#[tokio::test]
async fn an_unknown_article_gets_no_image() {
    let cache = Cache::new().await;
    let src = cache.serve("/a.png", &png(20, 10)).await;
    let error = cache.error(Uuid::now_v7(), &src).await;
    assert_eq!(error, Some(ImageError::UnknownArticle));
}

#[tokio::test]
async fn requests_for_one_image_at_the_same_time_share_one_fetch() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let slow = Duration::from_millis(200);
    let good = ResponseTemplate::new(200).set_body_bytes(png(20, 10));
    let good = cache.answer("/good", good.set_delay(slow)).await;
    let bad = cache
        .answer("/bad", ResponseTemplate::new(500).set_delay(slow))
        .await;

    let get = |src| cache.images.get(article, src);
    let (a, b, c, d, e) = tokio::join!(get(&good), get(&good), get(&good), get(&bad), get(&bad));
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    let error = ImageError::Fetch(FetchError::Status(500));
    assert_eq!((d.err(), e.err()), (Some(error), Some(error)));
    assert_eq!(cache.requests().await, 2);

    // A failure is not remembered.
    assert!(get(&bad).await.is_err());
    assert_eq!(cache.requests().await, 3);
}

#[tokio::test]
async fn an_abandoned_request_does_not_block_the_next_one() {
    let cache = Cache::new().await;
    let article = cache.article("a");
    let slow = ResponseTemplate::new(200)
        .set_body_bytes(png(20, 10))
        .set_delay(Duration::from_millis(200));
    let src = cache.answer("/a.png", slow).await;
    let abandoned = cache.images.get(article, &src);
    let abandoned = tokio::time::timeout(Duration::from_millis(50), abandoned).await;
    assert!(abandoned.is_err());
    assert_eq!(cache.error(article, &src).await, None);
}

#[tokio::test]
async fn at_most_six_images_are_fetched_at_once() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (active, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let counts = (active, most.clone());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (active, most) = counts.clone();
            tokio::spawn(async move {
                let _ = socket.read(&mut [0; 1024]).await;
                most.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(100)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                let head = "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n";
                let _ = socket
                    .write_all(&[head.as_bytes(), &png(20, 10)].concat())
                    .await;
            });
        }
    });

    let cache = Arc::new(Cache::reaching(MockServer::start().await, port));
    let article = cache.article("a");
    let gets: Vec<_> = (0..15)
        .map(|n| {
            let (cache, src) = (cache.clone(), format!("http://127.0.0.1:{port}/{n}"));
            tokio::spawn(async move {
                let src = Url::parse(&src).unwrap();
                cache.images.get(article, &src).await.is_ok()
            })
        })
        .collect();
    for get in gets {
        assert!(get.await.unwrap());
    }
    assert_eq!(most.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn images_are_kept_for_30_days_and_for_longer_in_saved_articles() {
    let cache = Cache::new().await;
    let (kept, other) = (cache.article("kept"), cache.article("other"));
    let only_other = cache.serve("/other.png", &png(20, 10)).await;
    let shared = cache.serve("/shared.png", &png(20, 10)).await;
    for (article, src) in [(other, &only_other), (other, &shared), (kept, &shared)] {
        cache.images.get(article, src).await.unwrap();
    }

    cache.images.clean(in_days(29)).unwrap();
    assert_eq!(cache.files().len(), 2);
    cache.store.set_saved(kept, true).unwrap();
    cache.images.clean(in_days(31)).unwrap();
    assert_eq!(cache.files().len(), 1);
    cache.images.get(kept, &shared).await.unwrap();
    assert_eq!(cache.requests().await, 2);
    cache.store.set_saved(kept, false).unwrap();
    cache.images.clean(in_days(31)).unwrap();
    assert!(cache.files().is_empty());
}

#[tokio::test]
async fn cleaning_removes_only_its_own_lost_files() {
    let cache = Cache::new().await;
    // Before the first image there is no folder.
    cache.images.clean(in_days(0)).unwrap();

    let article = cache.article("a");
    let src = cache.serve("/a.png", &png(20, 10)).await;
    cache.images.get(article, &src).await.unwrap();
    let folder = cache.folder.join("images");
    let lost = [folder.join("0".repeat(64)), folder.join("half.tmp")];
    let foreign = folder.join("notes.txt");
    for file in lost.iter().chain([&foreign]) {
        fs::write(file, "x").unwrap();
    }

    // They may belong to a fetch that is still running.
    cache.images.clean(in_days(0)).unwrap();
    assert_eq!(cache.files().len(), 4);
    cache.images.clean(in_days(2)).unwrap();
    assert_eq!(cache.files().len(), 2);
    assert!(foreign.exists());
}
