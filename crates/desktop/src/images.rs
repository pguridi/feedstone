//! Serves the images of articles as `feedstone-image://localhost/<article id>/<number>/<hash>`, and
//! those of an old version as `feedstone-image://localhost/<article id>/<version id>/<number>/<hash>`.
//! The number is a position in `ArticleView::images`, and the hash is that of the address there. The
//! article may have changed since the UI got it, and WebKit shows the old image again for an address
//! that it already knows.
//!
//! Icons and thumbnails are `feedstone-image://localhost/small/<file>`, with the name of the file: it is
//! made from what is in it, so another picture has another address. The icons that ship with the app are there
//! too, under shorter names, and only those that its list has.

use std::sync::Arc;

use feedstone_core::{
    catalogue::icons,
    images::Image,
    pictures::{FileKey, file_key},
};
use tauri::{
    Builder, Runtime,
    http::{Method, Request, Response, StatusCode, header},
};
use uuid::Uuid;

use crate::{
    backend::{Backend, backend},
    window::MAIN,
};

/// Adds the address scheme to the app.
pub fn serve<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol(
        "feedstone-image",
        |context, request, responder| {
            let app = context.app_handle().clone();
            let window = context.webview_label().to_owned();
            tauri::async_runtime::spawn(async move {
                let backend = backend(&app).ok();
                responder.respond(respond(backend.as_deref(), &window, &request).await);
            });
        },
    )
}

/// Answers with the image, or with an empty 404 whatever the reason. `backend` is `None` when
/// the store cannot be opened.
async fn respond(
    backend: Option<&Backend>,
    window: &str,
    request: &Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let image = match (backend, requested(window, request)) {
        (
            Some(backend),
            Some(Asked::OfArticle {
                article,
                version,
                number,
                hash,
            }),
        ) => backend.image(article, version, number, hash).await,
        (Some(backend), Some(Asked::Small(file))) => backend.small_copy(file).await,
        (_, Some(Asked::Shipped(icon))) => Some(Image {
            mime: "image/png",
            bytes: Arc::new(icon.to_vec()),
        }),
        _ => None,
    };
    let answer = Response::builder()
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
        // What the app keeps is in its own folder, where it is cleaned up.
        .header(header::CACHE_CONTROL, "no-store");
    let answer = match image {
        Some(Image { mime, bytes }) => answer
            .header(header::CONTENT_TYPE, mime)
            .body(Arc::unwrap_or_clone(bytes)),
        None => answer.status(StatusCode::NOT_FOUND).body(Vec::new()),
    };
    answer.expect("every header is valid")
}

/// What a request asks for.
enum Asked {
    OfArticle {
        article: Uuid,
        version: Option<Uuid>,
        number: usize,
        hash: u32,
    },
    Small(FileKey),
    Shipped(&'static [u8]),
}

/// There is one way to write each address.
fn requested(window: &str, request: &Request<Vec<u8>>) -> Option<Asked> {
    let uri = request.uri();
    if window != MAIN || request.method() != Method::GET {
        return None;
    }
    let path = uri.path().strip_prefix('/')?;
    if let Some(name) = path.strip_prefix("small/") {
        let shipped = || icons::named(name).map(Asked::Shipped);
        let asked = file_key(name).map(Asked::Small).or_else(shipped)?;
        let only = format!("feedstone-image://localhost/small/{name}");
        return (uri.to_string() == only).then_some(asked);
    }
    let parts: Vec<_> = path.splitn(5, '/').collect();
    let (article, version, number, hash) = match parts[..] {
        [article, number, hash] => (article, None, number, hash),
        [article, version, number, hash] => (article, Some(version), number, hash),
        _ => return None,
    };
    let article: Uuid = article.parse().ok()?;
    let version: Option<Uuid> = version.map(str::parse).transpose().ok()?;
    let number: usize = number.parse().ok()?;
    let hash = u32::from_str_radix(hash, 16).ok()?;
    let text = match version {
        Some(version) => format!("{article}/{version}"),
        None => article.to_string(),
    };
    let only = format!("feedstone-image://localhost/{text}/{number}/{hash:08x}");
    (uri.to_string() == only).then_some(Asked::OfArticle {
        article,
        version,
        number,
        hash,
    })
}

/// FNV-1a, as in `ui/src/reader/blocks/address.ts`. It only tells images of one article apart, so
/// it need not resist an attack: whoever finds two equal ones shows an image of their own.
pub fn hash_of(address: &str) -> u32 {
    address.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{collections::HashSet, fs, time::Duration};

    use feedstone_core::{
        blocks::{Block, BlockKind, Inline},
        extract::metadata::Metadata,
        fetch::Fetcher,
        pictures::file_name,
        store::{NewItem, Saved, Store},
    };
    use jiff::{SignedDuration, Timestamp};
    use sha2::{Digest, Sha256};
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;
    use crate::test_folder::Folder;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x14\0\0\0\x0a\x08\x06\0\0\0";

    fn at(path: &str) -> String {
        format!("feedstone-image://localhost/{path}")
    }

    /// The one article of these tests.
    pub(crate) fn new_item(feed_id: Uuid, blocks: Vec<Block>) -> NewItem {
        NewItem {
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: None,
            origin: None,
            feed_id,
            item_key: "a".into(),
            link: None,
            metadata: Metadata::default(),
            tags: vec![],
            blocks,
            text: String::new(),
        }
    }

    struct Setup {
        backend: Arc<Backend>,
        server: MockServer,
        article: Uuid,
        folder: Folder,
    }

    impl Setup {
        /// An article whose first image is good, and whose second one is a page.
        async fn new() -> Self {
            let server = MockServer::start().await;
            for (at, body) in [
                ("/good", PNG),
                ("/new", PNG),
                ("/page", b"<script>alert(1)</script>"),
            ] {
                let response = ResponseTemplate::new(200).set_body_raw(body, "image/png");
                Mock::given(path(at))
                    .respond_with(response)
                    .mount(&server)
                    .await;
            }
            let folder = Folder::new();
            let store = Arc::new(Store::open(&folder.0.join("test.db")).unwrap());
            let feed = "https://a.example/feed".parse().unwrap();
            let image = |at: &str| Block {
                id: 0,
                kind: BlockKind::Image {
                    src: format!("{}{at}", server.uri()).parse().unwrap(),
                    alt: String::new(),
                    caption: vec![],
                },
            };
            let feed = store.add_feed(&feed, "A", None).unwrap();
            let item = new_item(feed, vec![image("/good"), image("/page")]);
            let Saved::Created(article) = store.save_item(item).unwrap() else {
                panic!("expected a new article");
            };
            let allowed = HashSet::from([("127.0.0.1".to_owned(), server.address().port())]);
            let fetcher = Arc::new(Fetcher::new(allowed));
            Setup {
                backend: Arc::new(Backend::new(
                    store,
                    &folder.0,
                    fetcher,
                    Arc::new(|_: &url::Url| Ok(())),
                    Arc::new(crate::dialogs::Nobody),
                    Box::new(|_| {}),
                    std::time::Duration::ZERO,
                )),
                server,
                article,
                folder,
            }
        }

        /// The site changes the text, which has another image then. Gives the ID of the old one.
        fn change(&self) -> Uuid {
            let store = &self.backend.store;
            let kind = |kind| Block { id: 0, kind };
            let image = kind(BlockKind::Image {
                src: format!("{}/new", self.server.uri()).parse().unwrap(),
                alt: String::new(),
                caption: vec![],
            });
            let words = kind(BlockKind::Paragraph {
                text: vec![Inline::Text("Other words.".into())],
            });
            let feed = store.feeds().unwrap().remove(0).id;
            store.save_item(new_item(feed, vec![words, image])).unwrap();
            let history = store.article(self.article).unwrap().unwrap().history;
            history.compare_with.unwrap()
        }

        /// The address of the image at a position in an old version.
        fn image_of(&self, version: impl std::fmt::Display, number: usize, name: &str) -> String {
            let image = self.image(number, name);
            let id = self.article.to_string();
            image.replace(&id, &format!("{id}/{version}"))
        }

        /// The address of the image at a position, as the UI builds it.
        fn image(&self, number: usize, name: &str) -> String {
            let hash = hash_of(&format!("{}{name}", self.server.uri()));
            at(&format!("{}/{number}/{hash:08x}", self.article))
        }

        /// Puts a file where the small copies are, and gives its address.
        fn small(&self, bytes: &[u8]) -> String {
            let name = file_name(Sha256::digest(bytes).into());
            let folder = self.folder.0.join("pictures");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(&name), bytes).unwrap();
            at(&format!("small/{name}"))
        }

        async fn answer(&self, window: &str, method: Method, uri: &str) -> Response<Vec<u8>> {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .body(vec![])
                .unwrap();
            respond(Some(&self.backend), window, &request).await
        }

        async fn requests(&self) -> usize {
            self.server.received_requests().await.unwrap().len()
        }
    }

    fn assert_harmless(response: &Response<Vec<u8>>) {
        let header = |name: &str| response.headers()[name].to_str().unwrap();
        assert_eq!(header("x-content-type-options"), "nosniff");
        assert_eq!(header("content-security-policy"), "default-src 'none'");
        assert_eq!(header("cache-control"), "no-store");
    }

    fn assert_empty_404(response: &Response<Vec<u8>>, what: &str) {
        assert_eq!(response.status(), 404, "{what}");
        assert!(response.body().is_empty(), "{what}");
        assert!(!response.headers().contains_key("content-type"), "{what}");
        assert_harmless(response);
    }

    #[test]
    fn the_hash_is_the_one_of_the_ui() {
        // The same as in `Blocks.test.tsx`.
        assert_eq!(hash_of("https://images.example/b.png"), 0x3c95_4e1c);
    }

    #[tokio::test]
    async fn old_images_go_unless_their_article_is_saved() {
        let setup = Setup::new().await;
        let uri = setup.image(0, "/good");
        let later = Timestamp::now() + SignedDuration::from_hours(24 * 31);
        let get = async || {
            let answer = setup.answer("main", Method::GET, &uri).await;
            assert_eq!(answer.status(), StatusCode::OK);
        };
        get().await;
        setup.backend.store.set_saved(setup.article, true).unwrap();
        setup.backend.clean(later).unwrap();
        get().await;
        assert_eq!(setup.requests().await, 1);
        setup.backend.store.set_saved(setup.article, false).unwrap();
        setup.backend.clean(later).unwrap();
        get().await;
        assert_eq!(setup.requests().await, 2);
    }

    #[tokio::test]
    async fn an_image_is_served_by_article_and_number() {
        let setup = Setup::new().await;
        let uri = setup.image(0, "/good");
        let response = setup.answer("main", Method::GET, &uri).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(response.body(), PNG);
        assert_harmless(&response);
    }

    #[tokio::test]
    async fn pictures_of_an_old_version_load_only_when_it_is_open() {
        let setup = Setup::new().await;
        let version = setup.change();
        let (article, id) = (setup.article.to_string(), version.to_string());
        // Nothing asks for them but the UI, once it shows them.
        setup.backend.open_article(&article, true).await.unwrap();
        assert_eq!(setup.backend.article_versions(&article).unwrap().len(), 2);
        let compared = setup.backend.compare_versions(&article, [Some(&id), None]);
        compared.await.unwrap();
        let view = setup.backend.open_version(&article, &id).unwrap();
        assert_eq!(view.images.len(), 2);
        assert_eq!(setup.requests().await, 0);

        let old = setup.image_of(version, 0, "/good");
        let response = setup.answer("main", Method::GET, &old).await;
        assert_eq!(
            (response.status(), &response.body()[..]),
            (StatusCode::OK, PNG)
        );
        assert_harmless(&response);
        assert_eq!(setup.requests().await, 1);
    }

    #[tokio::test]
    async fn an_old_version_gives_only_its_own_pictures() {
        let setup = Setup::new().await;
        let version = setup.change();
        let id = setup.article;
        let good = setup.image_of(version, 0, "/good");
        let hash = good.rsplit('/').next().unwrap();
        for uri in [
            // That of the shown text, and those of the version without its name.
            setup.image_of(version, 0, "/new"),
            setup.image(0, "/good"),
            setup.image_of(version, 1, "/good"),
            setup.image_of(Uuid::now_v7(), 0, "/good"),
            setup.image_of(id, 0, "/good"),
            setup.image_of("", 0, "/good"),
            setup.image_of("..", 0, "/good"),
            setup.image_of(version.simple(), 0, "/good"),
            setup.image_of(version.to_string().to_uppercase(), 0, "/good"),
            setup.image_of(format!("{version}/{version}"), 0, "/good"),
            at(&format!("{version}/{version}/0/{hash}")),
            at(&format!("{version}/{id}/0/{hash}")),
            at(&format!("{version}/0/{hash}")),
            at(&format!("{id}/{version}/0/{hash}/")),
            at(&format!("{id}/{version}/00/{hash}")),
            at(&format!("{id}/{version}/0")),
        ] {
            let response = setup.answer("main", Method::GET, &uri).await;
            assert_empty_404(&response, &uri);
        }
        let response = setup.answer("other", Method::GET, &good).await;
        assert_empty_404(&response, "another window");
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn everything_else_gives_an_empty_404() {
        let setup = Setup::new().await;
        let id = setup.article;
        let upper = id.to_string().to_uppercase();
        let server = setup.server.uri();
        let good = setup.image(0, "/good");
        let hash = good.rsplit('/').next().unwrap();
        for uri in [
            // The image is now another one than when the UI got the article.
            setup.image(0, "/old"),
            setup.image(1, "/good"),
            at(&format!("{id}/0")),
            at(&format!("{id}/0/")),
            at(&format!("{id}/0/+{hash}")),
            at(&format!("{id}/0/0{hash}")),
            at(&format!("{id}/0/{hash}/")),
            at(&format!("{id}/0/{hash}?x")),
            at(&format!("{id}/2/{hash}")),
            at(&format!("{id}/4294967296/{hash}")),
            at(&format!("{id}/-1/{hash}")),
            at(&format!("{id}/+0/{hash}")),
            at(&format!("{id}/00/{hash}")),
            at(&format!("{id}/")),
            at(&format!("{id}")),
            at(&format!("/{id}/0/{hash}")),
            at(&format!("{id}/../{id}/0/{hash}")),
            at(&format!("{id}/..%2F0/{hash}")),
            at(&format!("{upper}/0/{hash}")),
            at(&format!("{}/0/{hash}", id.simple())),
            at(&format!("{}/0/{hash}", Uuid::now_v7())),
            format!("feedstone-image://evil.example/{id}/0/{hash}"),
            format!("feedstone-image://localhost:80/{id}/0/{hash}"),
            at(&format!("{server}/good")),
            at("../../test.db"),
            at("etc/passwd"),
            at(""),
        ] {
            let response = setup.answer("main", Method::GET, &uri).await;
            assert_empty_404(&response, &uri);
        }
        assert_eq!(setup.requests().await, 0);

        let page = setup.image(1, "/page");
        assert_empty_404(&setup.answer("main", Method::GET, &page).await, "a page");
    }

    #[tokio::test]
    async fn only_the_main_window_gets_images_and_only_by_reading() {
        let setup = Setup::new().await;
        let uri = setup.image(0, "/good");
        for (window, method) in [
            ("other", Method::GET),
            ("", Method::GET),
            ("Main", Method::GET),
            ("main", Method::POST),
            ("main", Method::HEAD),
        ] {
            let response = setup.answer(window, method, &uri).await;
            assert_empty_404(&response, window);
        }
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn a_small_copy_is_served_by_its_name() {
        let setup = Setup::new().await;
        let uri = setup.small(PNG);
        // As a list that is drawn while a refresh writes: nothing here waits for the store.
        let busy = setup.backend.store.hold();
        let get = setup.answer("main", Method::GET, &uri);
        let response = tokio::time::timeout(Duration::from_secs(20), get).await;
        drop(busy);
        let response = response.expect("it needs no store");
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(response.body(), PNG);
        assert_harmless(&response);
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn every_other_name_gives_an_empty_404_and_asks_nobody() {
        let setup = Setup::new().await;
        let good = setup.small(PNG);
        let name = good.rsplit('/').next().unwrap();
        let page = setup.small(b"<script>alert(1)</script>");
        // Damaged since it was written.
        let damaged = setup.small(&[PNG, b"x"].concat());
        let folder = setup.folder.0.join("pictures");
        fs::write(folder.join(damaged.rsplit('/').next().unwrap()), PNG).unwrap();
        fs::write(folder.join("other.png"), PNG).unwrap();
        for uri in [
            page,
            damaged,
            at(&format!("small/{}", "0".repeat(64))),
            at(&format!("small/{}", &name[1..])),
            at(&format!("small/{name}0")),
            at(&format!("small/{}", name.to_uppercase())),
            at(&format!("Small/{name}")),
            at(&format!("small/{name}/")),
            at(&format!("small//{name}")),
            at(&format!("small/{name}?x")),
            at(&format!("small/{name}/0/00000000")),
            at(&format!("small/../small/{name}")),
            at(&format!("small/..%2Fpictures%2F{name}")),
            at("small/../test.db"),
            at("small/other.png"),
            at("small/"),
            at("small"),
            at(name),
            format!("feedstone-image://evil.example/small/{name}"),
            format!("feedstone-image://localhost:80/small/{name}"),
        ] {
            let response = setup.answer("main", Method::GET, &uri).await;
            assert_empty_404(&response, &uri);
        }
        for (window, method) in [
            ("other", Method::GET),
            ("main", Method::POST),
            ("main", Method::HEAD),
        ] {
            let response = setup.answer(window, method, &good).await;
            assert_empty_404(&response, window);
        }
        assert_eq!(setup.requests().await, 0);
    }

    /// The first of the list.
    fn shipped() -> (&'static str, &'static [u8]) {
        let name = icons::LIST.split_whitespace().nth(1).unwrap();
        (name, icons::named(name).unwrap())
    }

    #[tokio::test]
    async fn an_icon_that_ships_is_served_by_its_name_and_asks_nobody() {
        let setup = Setup::new().await;
        let (name, icon) = shipped();
        let uri = at(&format!("small/{name}"));
        let response = setup.answer("main", Method::GET, &uri).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(response.body(), icon);
        assert_harmless(&response);
        // It is not written to the folder of the small copies.
        assert!(!setup.folder.0.join("pictures").exists());
        for uri in [
            at("small/00000000"),
            at("small/lwn"),
            at("small/icons.bin"),
            at(&format!("small/{}", &name[1..])),
            at(&format!("small/{name}0")),
            at(&format!("small/{}g", &name[1..])),
            at(&format!("small/%{name}")),
            at(&format!("small/{name}?x")),
            at(&format!("small/{name}/")),
            at(&format!("small/../small/{name}")),
            at(&format!("small/..%2Fsmall%2F{name}")),
            at(name),
            format!("feedstone-image://evil.example/small/{name}"),
        ] {
            let response = setup.answer("main", Method::GET, &uri).await;
            assert_empty_404(&response, &uri);
        }
        for (window, method) in [("other", Method::GET), ("main", Method::POST)] {
            let response = setup.answer(window, method, &uri).await;
            assert_empty_404(&response, window);
        }
        assert_eq!(setup.requests().await, 0);
    }

    #[tokio::test]
    async fn there_are_no_images_before_the_store_is_open() {
        let request = Request::builder()
            .uri(at(&format!("{}/0/00000000", Uuid::now_v7())))
            .body(vec![])
            .unwrap();
        assert_empty_404(&respond(None, "main", &request).await, "no store");
    }
}
