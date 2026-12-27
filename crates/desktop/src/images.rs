//! Serves the images of articles as `feedstone-image://localhost/<article id>/<number>`, where the
//! number is a position in `ArticleView::images`.

use std::sync::Arc;

use feedstone_core::images::Image;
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
        (Some(backend), Some((article, number))) => backend.image(article, number).await,
        _ => None,
    };
    let answer = Response::builder()
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
        // An updated article can have another image at the same number.
        .header(header::CACHE_CONTROL, "no-store");
    let answer = match image {
        Some(Image { mime, bytes }) => answer
            .header(header::CONTENT_TYPE, mime)
            .body(Arc::unwrap_or_clone(bytes)),
        None => answer.status(StatusCode::NOT_FOUND).body(Vec::new()),
    };
    answer.expect("every header is valid")
}

/// The article and number a request asks for. There is one way to write each address.
fn requested(window: &str, request: &Request<Vec<u8>>) -> Option<(Uuid, usize)> {
    let uri = request.uri();
    if window != MAIN || request.method() != Method::GET {
        return None;
    }
    let (article, number) = uri.path().strip_prefix('/')?.split_once('/')?;
    let (article, number): (Uuid, usize) = (article.parse().ok()?, number.parse().ok()?);
    let only = format!("feedstone-image://localhost/{article}/{number}");
    (uri.to_string() == only).then_some((article, number))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::PathBuf};

    use feedstone_core::{
        blocks::{Block, BlockKind},
        extract::metadata::Metadata,
        fetch::Fetcher,
        store::{NewItem, Saved, Store},
    };
    use jiff::{SignedDuration, Timestamp};
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x14\0\0\0\x0a\x08\x06\0\0\0";

    fn at(path: &str) -> String {
        format!("feedstone-image://localhost/{path}")
    }

    struct Setup {
        folder: PathBuf,
        backend: Backend,
        server: MockServer,
        article: Uuid,
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    impl Setup {
        /// An article whose first image is good, and whose second one is a page.
        async fn new() -> Self {
            let server = MockServer::start().await;
            for (at, body) in [("/good", PNG), ("/page", b"<script>alert(1)</script>")] {
                let response = ResponseTemplate::new(200).set_body_raw(body, "image/png");
                Mock::given(path(at))
                    .respond_with(response)
                    .mount(&server)
                    .await;
            }
            let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
            fs::create_dir(&folder).unwrap();
            let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
            let feed = "https://a.example/feed".parse().unwrap();
            let image = |at: &str| Block {
                id: 0,
                kind: BlockKind::Image {
                    src: format!("{}{at}", server.uri()).parse().unwrap(),
                    alt: String::new(),
                    caption: vec![],
                },
            };
            let item = NewItem {
                is_excerpt: false,
                feed_id: store.add_feed(&feed, "A", None).unwrap(),
                item_key: "a".into(),
                link: None,
                metadata: Metadata::default(),
                tags: vec![],
                blocks: vec![image("/good"), image("/page")],
                text: String::new(),
            };
            let Saved::Created(article) = store.save_item(item).unwrap() else {
                panic!("expected a new article");
            };
            let allowed = HashSet::from([("127.0.0.1".to_owned(), server.address().port())]);
            let fetcher = Arc::new(Fetcher::new(allowed));
            Setup {
                backend: Backend::new(
                    store,
                    folder.join("images"),
                    fetcher,
                    Arc::new(|_: &url::Url| Ok(())),
                    Box::new(|| {}),
                ),
                folder,
                server,
                article,
            }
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
    }

    fn assert_empty_404(response: &Response<Vec<u8>>, what: &str) {
        assert_eq!(response.status(), 404, "{what}");
        assert!(response.body().is_empty(), "{what}");
        assert!(!response.headers().contains_key("content-type"), "{what}");
        assert_harmless(response);
    }

    #[tokio::test]
    async fn old_images_go_unless_their_article_is_saved() {
        let setup = Setup::new().await;
        let uri = at(&format!("{}/0", setup.article));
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
        let uri = at(&format!("{}/0", setup.article));
        let response = setup.answer("main", Method::GET, &uri).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(response.body(), PNG);
        assert_harmless(&response);
    }

    #[tokio::test]
    async fn everything_else_gives_an_empty_404() {
        let setup = Setup::new().await;
        let id = setup.article;
        let upper = id.to_string().to_uppercase();
        let server = setup.server.uri();
        for uri in [
            at(&format!("{id}/2")),
            at(&format!("{id}/4294967296")),
            at(&format!("{id}/-1")),
            at(&format!("{id}/+0")),
            at(&format!("{id}/00")),
            at(&format!("{id}/")),
            at(&format!("{id}")),
            at(&format!("{id}/0/")),
            at(&format!("/{id}/0")),
            at(&format!("{id}/0?x")),
            at(&format!("{id}/../{id}/0")),
            at(&format!("{id}/..%2F0")),
            at(&format!("{upper}/0")),
            at(&format!("{}/0", id.simple())),
            at(&format!("{}/0", Uuid::now_v7())),
            format!("feedstone-image://evil.example/{id}/0"),
            format!("feedstone-image://localhost:80/{id}/0"),
            at(&format!("{server}/good")),
            at("../../test.db"),
            at("etc/passwd"),
            at(""),
        ] {
            let response = setup.answer("main", Method::GET, &uri).await;
            assert_empty_404(&response, &uri);
        }
        assert_eq!(setup.requests().await, 0);

        let page = at(&format!("{id}/1"));
        assert_empty_404(&setup.answer("main", Method::GET, &page).await, "a page");
    }

    #[tokio::test]
    async fn only_the_main_window_gets_images_and_only_by_reading() {
        let setup = Setup::new().await;
        let uri = at(&format!("{}/0", setup.article));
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
    async fn there_are_no_images_before_the_store_is_open() {
        let request = Request::builder()
            .uri(at(&format!("{}/0", Uuid::now_v7())))
            .body(vec![])
            .unwrap();
        assert_empty_404(&respond(None, "main", &request).await, "no store");
    }
}
