//! The whole path, against a local server and a real SQLite file.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::ExtractError;
use feedstone_core::extract::metadata::{Metadata, Origin};
use feedstone_core::fetch::{FetchError, Fetcher};
use feedstone_core::pipeline::{
    Pace, PipelineError, Refresh, forgive_failure, is_due, is_paused, load_full, refresh,
    subscribe, was_reached,
};
use feedstone_core::sources::SourceError;
use feedstone_core::store::{
    Article, ContentSource, Failing, FeedError, FetchState, NewItem, Saved, Store, StoreError,
};
use jiff::{SignedDuration, Timestamp};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, headers, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::TestFolder;

const EXCERPT: &str = "The harbour light is back.";
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// A site on this computer, a fetcher that may contact it, and an empty store.
struct Site {
    server: MockServer,
    fetcher: Fetcher,
    store: Store,
    folder: TestFolder,
}

impl Site {
    async fn new() -> Site {
        let server = MockServer::start().await;
        let folder = TestFolder::new();
        Site {
            fetcher: allowing(&[&server]),
            store: Store::open(&folder.join("test.db")).unwrap(),
            server,
            folder,
        }
    }

    /// A site that serves `rss` at `/feed`, with a subscription to it.
    async fn subscribed(rss: &str) -> (Site, Uuid) {
        let site = Site::new().await;
        site.serve("/feed", feed_response(rss)).await;
        let feed = site.subscribe("/feed").await.unwrap();
        (site, feed)
    }

    /// Like `subscribed`, with one excerpt whose page is at `/post`.
    async fn with_excerpt() -> (Site, Uuid, Uuid) {
        let (site, feed) = Site::subscribed(&rss(&item("one", "Light", EXCERPT))).await;
        let article = site.only_article();
        (site, feed, article)
    }

    fn url(&self, at: &str) -> Url {
        Url::parse(&self.server.uri()).unwrap().join(at).unwrap()
    }

    /// Answers at this path, instead of what was there before.
    async fn serve(&self, at: &str, response: ResponseTemplate) {
        serve(&self.server, at, response).await;
    }

    /// Forgets every answer.
    async fn reset(&self) {
        self.server.reset().await;
    }

    async fn subscribe(&self, at: &str) -> Result<Uuid, PipelineError> {
        subscribe(&self.url(at), &self.fetcher, &self.store).await
    }

    async fn refresh(&self, feed: Uuid) -> Result<Refresh, PipelineError> {
        refresh(feed, &self.fetcher, &self.store).await
    }

    async fn load(&self, article: Uuid) -> Result<(), PipelineError> {
        load_full(article, &self.fetcher, &Pace::new(), &self.store).await
    }

    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    fn text(&self, id: Uuid) -> String {
        plain_text(&self.article(id).blocks)
    }

    fn only_article(&self) -> Uuid {
        let latest = self.store.latest(10).unwrap();
        assert_eq!(latest.len(), 1);
        latest[0].id
    }

    fn state(&self, feed: Uuid) -> FetchState {
        self.store.fetch_state(feed).unwrap()
    }

    /// A second connection to the same database, to put it in a state that is hard to reach.
    fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.folder.join("test.db")).unwrap()
    }

    /// Makes it look as if the feed brought this much today.
    fn fill(&self, feed: Uuid, bytes: u32) {
        let filler = large_item(feed, "filler", 100);
        let Ok(Saved::Created(id)) = self.store.save_item(filler) else {
            panic!("the filler is new");
        };
        self.database()
            .execute(
                "UPDATE recent_content SET bytes = ?1 WHERE article_id = ?2",
                rusqlite::params![bytes, id.as_bytes()],
            )
            .unwrap();
    }

    /// How often this path was asked for since the last reset.
    async fn hits(&self, at: &str) -> usize {
        let requests = self.server.received_requests().await.unwrap();
        requests.iter().filter(|r| r.url.path() == at).count()
    }

    /// Checks that the article still holds only what the feed said.
    fn assert_keeps_excerpt(&self, article: Uuid) {
        assert_eq!(self.text(article), EXCERPT);
        assert_eq!(self.article(article).content_source, ContentSource::Feed);
    }
}

macro_rules! assert_error {
    ($error:expr, $expected:pat $(if $guard:expr)?) => {{
        let error = $error;
        assert!(matches!(error, $expected $(if $guard)?), "{error:?}");
    }};
}

fn allowing(servers: &[&MockServer]) -> Fetcher {
    let host = |server: &&MockServer| ("127.0.0.1".to_owned(), server.address().port());
    Fetcher::new(servers.iter().map(host).collect::<HashSet<_>>())
}

async fn serve(server: &MockServer, at: &str, response: ResponseTemplate) {
    Mock::given(path(at))
        .respond_with(response)
        .mount(server)
        .await;
}

fn item(id: &str, title: &str, description: &str) -> String {
    format!(
        "<item><title>{title}</title><link>/post</link><guid>{id}</guid>\
         <pubDate>Sat, 26 Dec 2026 10:00:00 GMT</pubDate><category>Harbour</category>\
         <description>{description}</description></item>"
    )
}

fn rss(items: &str) -> String {
    format!("<rss version=\"2.0\"><channel><title>Pier</title>{items}</channel></rss>")
}

/// Names a feed in the head of a page.
fn feed_link(to: &str) -> String {
    format!("<link rel=alternate type='application/rss+xml' href='{to}'>")
}

fn feed_response(rss: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(rss, "application/rss+xml")
}

fn html(body: impl Into<String>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into(), "text/html; charset=utf-8")
}

fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

/// A whole article, with the given word in its text.
fn page(word: &str) -> String {
    let paragraph = |start: &str| {
        format!(
            "<p>{start} the keepers climbed the {word} stairs every evening, cleaned the glass, \
             filled the lamp with oil, and wrote the weather in a book that is still kept there.</p>"
        )
    };
    format!(
        "<html lang=en><head><title>Light</title>\
         <meta property='og:title' content='The harbour light returns'>\
         <meta name=author content='Ana Mar'>\
         <meta property='article:tag' content='Lighthouses'></head>\
         <body><article><h1>Light</h1>{}{}{}{}</article></body></html>",
        paragraph("For ten years"),
        paragraph("Before the storm"),
        paragraph("In the winter"),
        paragraph("Until last week"),
    )
}

/// Like `page`, with another title everywhere and a canonical link.
fn page_titled(title: &str, canonical: &str) -> String {
    page("spiral")
        .replace("The harbour light returns", title)
        .replace("<title>Light", &format!("<title>{title}"))
        .replace("<h1>Light", &format!("<h1>{title}"))
        .replace(
            "</head>",
            &format!("<link rel=canonical href='{canonical}'></head>"),
        )
}

/// Seconds from now until the feed may be fetched again.
fn wait(state: &FetchState) -> i64 {
    let next = state.next_at.expect("the next fetch is planned");
    next.duration_since(Timestamp::now()).as_secs()
}

fn assert_waits(state: &FetchState, seconds: i64) {
    let wait = wait(state);
    assert!(
        (seconds - 20..=seconds).contains(&wait),
        "waits {wait} seconds, not {seconds}"
    );
}

// Subscribing

#[tokio::test]
async fn subscribing_to_a_feed_saves_its_items() {
    let (site, feed) = Site::subscribed(&rss(&item("one", "Light", EXCERPT))).await;
    let saved = site.store.feed(feed).unwrap().unwrap();
    assert_eq!(saved.url, site.url("/feed"));
    assert_eq!(saved.title, "Pier");
    let article = site.article(site.only_article());
    assert_eq!(article.metadata.title.unwrap().value, "Light");
    assert_eq!(article.tags[0].display, "Harbour");
    assert_eq!(article.link, Some(site.url("/post")));
    assert_waits(&site.state(feed), 30 * MINUTE);
}

#[tokio::test]
async fn subscribing_to_a_page_finds_its_feed() {
    let site = Site::new().await;
    // The first two are not feeds, so the third one counts.
    let head = ["/gone", "/page", "/feed", "/other"]
        .map(feed_link)
        .concat();
    site.serve(
        "/",
        html(format!("<html><head>{head}</head><body>Hi</body></html>")),
    )
    .await;
    site.serve("/page", html("<p>Not a feed")).await;
    site.serve("/feed", feed_response(&rss(&item("one", "Light", EXCERPT))))
        .await;
    let feed = site.subscribe("/").await.unwrap();
    assert_eq!(
        site.store.feed(feed).unwrap().unwrap().url,
        site.url("/feed")
    );
    assert_eq!(site.hits("/other").await, 0);
    site.only_article();
}

#[tokio::test]
async fn subscribing_tries_at_most_five_feeds() {
    let site = Site::new().await;
    let links: String = (1..=8).map(|n| feed_link(&format!("/{n}"))).collect();
    site.serve("/", html(format!("<html><head>{links}</head></html>")))
        .await;
    site.serve("/6", feed_response(&rss(""))).await;
    assert_error!(
        site.subscribe("/").await.unwrap_err(),
        PipelineError::Fetch(FetchError::Status(404))
    );
    assert_eq!(site.hits("/5").await, 1);
    assert_eq!(site.hits("/6").await, 0);
    assert_eq!(site.store.feeds().unwrap(), []);
}

#[tokio::test]
async fn subscribing_to_a_failing_address_reports_its_status() {
    let site = Site::new().await;
    assert_error!(
        site.subscribe("/nothing").await.unwrap_err(),
        PipelineError::Fetch(FetchError::Status(404))
    );
    assert_eq!(site.store.feeds().unwrap(), []);
}

/// A page must not make us look around the home network.
#[tokio::test]
async fn a_page_cannot_send_us_to_a_private_address() {
    let site = Site::new().await;
    let private = MockServer::start().await;
    serve(&private, "/feed", feed_response(&rss(""))).await;
    let link = feed_link(&format!("{}/feed", private.uri()));
    site.serve("/", html(link)).await;
    assert!(site.subscribe("/").await.is_err());
    assert!(private.received_requests().await.unwrap().is_empty());
}

// Refreshing

#[tokio::test]
async fn refresh_counts_what_changed() {
    let one = item("one", "Light", EXCERPT);
    let (site, feed) = Site::subscribed(&rss(&one)).await;
    site.reset().await;
    let edited = item("one", "Light", "The light is out again.");
    let two = item("two", "Tide", "Low tide.");
    site.serve("/feed", feed_response(&rss(&(edited.clone() + &two))))
        .await;
    assert_eq!(
        site.refresh(feed).await.unwrap(),
        Refresh {
            created: 1,
            updated: 1,
            unchanged: 0
        }
    );
    assert_eq!(
        site.refresh(feed).await.unwrap(),
        Refresh {
            unchanged: 2,
            ..Refresh::default()
        }
    );
}

#[tokio::test]
async fn an_unchanged_feed_is_not_sent_again() {
    let site = Site::new().await;
    let first = feed_response(&rss(&item("one", "Light", EXCERPT)))
        .insert_header("etag", "\"v1\"")
        .insert_header("last-modified", "Sat, 26 Dec 2026 10:00:00 GMT");
    site.serve("/feed", first).await;
    let feed = site.subscribe("/feed").await.unwrap();

    site.reset().await;
    Mock::given(path("/feed"))
        .and(header("if-none-match", "\"v1\""))
        // `wiremock` splits values at commas.
        .and(headers(
            "if-modified-since",
            vec!["Sat", "26 Dec 2026 10:00:00 GMT"],
        ))
        .respond_with(ResponseTemplate::new(304))
        .mount(&site.server)
        .await;
    // Twice, because a 304 must not lose the ETag.
    for _ in 0..2 {
        assert_eq!(site.refresh(feed).await.unwrap(), Refresh::default());
    }
    assert_eq!(site.text(site.only_article()), EXCERPT);
    assert_eq!(site.state(feed).etag.as_deref(), Some("\"v1\""));
    assert_waits(&site.state(feed), 30 * MINUTE);
}

#[tokio::test]
async fn an_etag_from_another_site_is_not_kept() {
    let mut site = Site::new().await;
    let other = MockServer::start().await;
    site.fetcher = allowing(&[&site.server, &other]);
    let elsewhere = feed_response(&rss(&item("one", "Light", EXCERPT)))
        .insert_header("etag", "\"v1\"")
        .insert_header("last-modified", "Sat, 26 Dec 2026 10:00:00 GMT");
    serve(&other, "/moved", elsewhere).await;
    site.serve("/feed", redirect(&format!("{}/moved", other.uri())))
        .await;
    let feed = site.subscribe("/feed").await.unwrap();
    let state = site.state(feed);
    assert_eq!((state.etag, state.last_modified), (None, None));
    // The link stays as the user gave it.
    assert_eq!(
        site.store.feed(feed).unwrap().unwrap().url,
        site.url("/feed")
    );
}

#[tokio::test]
async fn a_failing_feed_keeps_its_items_and_waits_longer_each_time() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.reset().await;
    site.serve("/feed", ResponseTemplate::new(500)).await;
    for (failures, wait) in [
        (1, 30 * MINUTE),
        (2, HOUR),
        (3, 2 * HOUR),
        (4, 4 * HOUR),
        (5, 8 * HOUR),
        (6, 16 * HOUR),
        (7, 24 * HOUR),
        (8, 24 * HOUR),
    ] {
        assert_error!(
            site.refresh(feed).await.unwrap_err(),
            PipelineError::Fetch(FetchError::Status(500))
        );
        assert_eq!(site.state(feed).failures, failures);
        assert_waits(&site.state(feed), wait);
    }
    site.assert_keeps_excerpt(article);

    site.reset().await;
    site.serve("/feed", feed_response(&rss(""))).await;
    site.refresh(feed).await.unwrap();
    assert_eq!(site.state(feed).failures, 0);
    assert_waits(&site.state(feed), 30 * MINUTE);
}

#[tokio::test]
async fn every_failure_is_remembered_until_the_feed_works() {
    let (mut site, feed) = Site::subscribed(&rss("")).await;
    assert_eq!(site.state(feed).last_error, None);
    let database = rusqlite::Connection::open(site.folder.join("test.db")).unwrap();
    let good = || feed_response(&rss(&item("one", "Light", EXCERPT)));
    let answers = [
        (ResponseTemplate::new(404), FeedError::NotFound),
        (ResponseTemplate::new(410), FeedError::Gone),
        (ResponseTemplate::new(403), FeedError::Refused),
        (ResponseTemplate::new(429), FeedError::Refused),
        (ResponseTemplate::new(503), FeedError::Server),
        (redirect("/feed"), FeedError::Server),
        (redirect("file:///etc/passwd"), FeedError::InvalidLink),
        (html("<p>Back soon"), FeedError::NotAFeed),
        (feed_response("<rss><channel>"), FeedError::NotAFeed),
        // Nothing is wrong with the feed, but its items cannot be saved.
        (good(), FeedError::Storage),
    ];
    for (n, (answer, expected)) in answers.into_iter().enumerate() {
        let is_storage = expected == FeedError::Storage;
        if is_storage {
            let hide = "ALTER TABLE article_tag RENAME TO hidden";
            database.execute_batch(hide).unwrap();
        }
        site.reset().await;
        site.serve("/feed", answer).await;
        assert!(site.refresh(feed).await.is_err(), "{expected:?}");
        assert_eq!(site.state(feed).last_error, Some(expected));
        assert_eq!(site.state(feed).failures, 1);
        if is_storage {
            let show = "ALTER TABLE hidden RENAME TO article_tag";
            database.execute_batch(show).unwrap();
        }

        // Both kinds of success.
        site.reset().await;
        let works = if n % 2 == 0 {
            ResponseTemplate::new(304)
        } else {
            good()
        };
        site.serve("/feed", works).await;
        site.refresh(feed).await.unwrap();
        assert_eq!(site.state(feed).last_error, None, "after {expected:?}");
        assert_eq!(site.state(feed).failures, 0);
    }

    let allowed = std::mem::replace(&mut site.fetcher, allowing(&[]));
    assert!(site.refresh(feed).await.is_err());
    assert_eq!(site.state(feed).last_error, Some(FeedError::BlockedAddress));
    site.fetcher = allowed;
    // The feed is now at an address where nothing answers.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    site.fetcher = Fetcher::new(HashSet::from([("127.0.0.1".to_owned(), port)]));
    let address = format!("http://127.0.0.1:{port}/feed");
    let moved = database.execute("UPDATE feed SET url = ?1", [address]);
    assert_eq!(moved.unwrap(), 1);
    assert!(site.refresh(feed).await.is_err());
    assert_eq!(site.state(feed).last_error, Some(FeedError::Network));
    assert_eq!(site.state(feed).failures, 2);
}

#[test]
fn slow_and_large_answers_have_their_own_reason() {
    for (error, expected) in [
        (FetchError::Timeout, FeedError::Timeout),
        (FetchError::TooLarge, FeedError::TooLarge),
    ] {
        assert_eq!(FeedError::from(&PipelineError::Fetch(error)), expected);
    }
}

#[tokio::test]
async fn the_site_of_a_feed_and_its_excerpts_are_saved() {
    let site = Site::new().await;
    let feed = "<rss version='2.0'><channel><title>Pier</title><link>https://pier.example/</link>"
        .to_owned()
        + &item("one", "Light", EXCERPT)
        + "</channel></rss>";
    site.serve("/feed", feed_response(&feed)).await;
    site.subscribe("/feed").await.unwrap();
    let info = &site.store.feed_infos().unwrap()[0];
    assert_eq!(
        info.site.as_ref().map(Url::as_str),
        Some("https://pier.example/")
    );
    let article = site.only_article();
    assert!(site.article(article).is_excerpt);
    site.serve("/post", html(page("iron"))).await;
    site.load(article).await.unwrap();
    assert!(!site.article(article).is_excerpt);
}

#[tokio::test]
async fn many_failures_do_not_overflow() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let state = FetchState {
        failures: u32::MAX,
        ..FetchState::default()
    };
    site.store.set_fetch_state(feed, &state).unwrap();
    site.reset().await;
    assert!(site.refresh(feed).await.is_err());
    assert_waits(&site.state(feed), 24 * HOUR);
}

#[tokio::test]
async fn a_broken_feed_counts_as_a_failure() {
    let site = Site::new().await;
    let good = feed_response(&rss(&item("one", "Light", EXCERPT))).insert_header("etag", "\"v1\"");
    site.serve("/feed", good).await;
    let feed = site.subscribe("/feed").await.unwrap();
    site.reset().await;
    site.serve(
        "/feed",
        html("<p>Back soon").insert_header("etag", "\"v2\""),
    )
    .await;
    assert_error!(
        site.refresh(feed).await.unwrap_err(),
        PipelineError::Source(_)
    );
    let state = site.state(feed);
    assert_eq!(state.failures, 1);
    // The tag of the broken answer would hide the next good one behind a 304.
    assert_eq!(state.etag.as_deref(), Some("\"v1\""));
    assert_eq!(site.text(site.only_article()), EXCERPT);
}

#[tokio::test]
async fn retry_after_is_respected_up_to_a_day() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    for (status, asked, wait) in [
        (503, "7200", 2 * HOUR),
        // Never sooner than without it. This is the second failure.
        (429, "60", HOUR),
        (429, "4000000000", 24 * HOUR),
        (429, "99999999999", 24 * HOUR),
        (429, "Fri, 31 Dec 9999 23:59:59 GMT", 24 * HOUR),
        (200, "7200", 2 * HOUR),
        (304, "7200", 2 * HOUR),
    ] {
        site.reset().await;
        let response = match status {
            200 => feed_response(&rss("")),
            _ => ResponseTemplate::new(status),
        };
        site.serve("/feed", response.insert_header("retry-after", asked))
            .await;
        let _ = site.refresh(feed).await;
        assert_waits(&site.state(feed), wait);
        assert!(is_paused(&site.state(feed), Timestamp::now()), "{asked}");
    }
    site.reset().await;
    site.serve("/feed", ResponseTemplate::new(503)).await;
    let _ = site.refresh(feed).await;
    // It waits, but the server did not ask for it.
    assert!(!is_paused(&site.state(feed), Timestamp::now()));
}

#[tokio::test]
async fn unknown_ids_are_not_found() {
    let site = Site::new().await;
    let refreshed = site.refresh(Uuid::now_v7()).await.unwrap_err();
    let loaded = site.load(Uuid::now_v7()).await.unwrap_err();
    for error in [refreshed, loaded] {
        assert!(
            matches!(error, PipelineError::Store(StoreError::NotFound)),
            "{error:?}"
        );
    }
}

// Loading the full article

#[tokio::test]
async fn loading_replaces_the_excerpt_with_the_page() {
    let (site, _, article) = Site::with_excerpt().await;
    site.serve("/post", html(page("spiral"))).await;
    site.load(article).await.unwrap();

    assert!(site.text(article).contains("spiral"));
    let loaded = site.article(article);
    assert_eq!(loaded.content_source, ContentSource::Page);
    let metadata = loaded.metadata;
    let title = metadata.title.unwrap();
    assert_eq!(title.value, "The harbour light returns");
    assert_eq!(title.origin, Origin::Meta);
    assert_eq!(metadata.authors.unwrap().value, ["Ana Mar"]);
    // Only the feed says when.
    assert_eq!(metadata.published.unwrap().origin, Origin::Feed);
    let tags: Vec<_> = loaded.tags.iter().map(|tag| tag.display.as_str()).collect();
    assert_eq!(tags.len(), 2, "{tags:?}");
    assert!(tags.contains(&"Lighthouses") && tags.contains(&"Harbour"));

    // It is complete, so it is not fetched again.
    site.load(article).await.unwrap();
    assert_eq!(site.hits("/post").await, 1);
}

#[tokio::test]
async fn a_refresh_keeps_the_page_until_the_entry_changes() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.serve("/post", html(page("spiral"))).await;
    site.load(article).await.unwrap();
    assert_eq!(site.refresh(feed).await.unwrap().unchanged, 1);
    assert!(site.text(article).contains("spiral"));
    site.load(article).await.unwrap();
    assert_eq!(site.hits("/post").await, 1);

    site.reset().await;
    let edited = rss(&item("one", "Light", "The light is back, corrected."));
    site.serve("/feed", feed_response(&edited)).await;
    site.serve("/post", html(page("wooden"))).await;
    assert_eq!(site.refresh(feed).await.unwrap().updated, 1);
    assert!(site.text(article).contains("spiral"));
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("wooden"));
    assert!(!site.article(article).page_outdated);
}

#[tokio::test]
async fn a_page_that_cannot_be_read_keeps_the_excerpt() {
    let (site, _, article) = Site::with_excerpt().await;
    let check = "<title>Wait</title><p>Checking your browser before you continue.";
    site.serve("/post", html(check)).await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::Extract(ExtractError::BotCheck)
    );
    site.assert_keeps_excerpt(article);

    for status in [403, 404, 500] {
        site.reset().await;
        let page = ResponseTemplate::new(status).set_body_raw(page("spiral"), "text/html");
        site.serve("/post", page).await;
        assert_error!(site.load(article).await.unwrap_err(), PipelineError::Fetch(FetchError::Status(found)) if found == status);
        site.assert_keeps_excerpt(article);
    }

    // Too dangerous to parse.
    site.reset().await;
    site.serve("/post", html("<div>".repeat(50_000))).await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::Extract(ExtractError::TooDeep)
    );
    site.assert_keeps_excerpt(article);
}

/// What the page shows until the part comes also names somebody, and with two names nobody is the author.
#[tokio::test]
async fn a_part_that_comes_later_says_who_wrote_it() {
    let (site, _, article) = Site::with_excerpt().await;
    let whole = page("spiral").replace("<meta name=author content='Ana Mar'>", "");
    let (start, rest) = whole.split_once("<h1>Light</h1>").unwrap();
    let (text, end) = rest.split_once("</article>").unwrap();
    let late = format!(
        "{start}<h1>Light</h1><!--$?--><template id=\"B:0\"></template>\
         <a rel=author>The newsroom</a><!--/$--></article>\
         <div hidden id=\"S:0\"><a rel=author>Ana Mar</a>{text}</div>\
         <script>$RC(\"B:0\",\"S:0\")</script>{end}"
    );
    site.serve("/post", html(late)).await;
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("spiral"));
    let authors = site.article(article).metadata.authors.unwrap();
    assert_eq!(authors.value, ["Ana Mar"]);
}

#[tokio::test]
async fn a_page_for_subscribers_keeps_the_excerpt() {
    let (site, _, article) = Site::with_excerpt().await;
    let data = r#"{"@type": "NewsArticle", "isAccessibleForFree": false,
        "hasPart": {"isAccessibleForFree": false, "cssSelector": ".paywall"}}"#;
    let hidden = page("spiral").replace("<article>", "<article class='paywall' hidden>");
    assert!(hidden.contains("hidden"));
    let cut = format!("<script type='application/ld+json'>{data}</script>{hidden}");
    site.serve("/post", html(cut)).await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::Extract(ExtractError::Paywalled)
    );
    site.assert_keeps_excerpt(article);
}

#[tokio::test]
async fn a_shorter_page_keeps_the_text_of_the_feed() {
    let (site, _, article) = Site::with_excerpt().await;
    site.serve("/post", html("<article><p>Subscribe.</p></article>"))
        .await;
    site.load(article).await.unwrap();
    assert_eq!(site.text(article), EXCERPT);
}

#[tokio::test]
async fn a_page_on_another_site_never_replaces_the_text() {
    let (mut site, _, article) = Site::with_excerpt().await;
    let other = MockServer::start().await;
    site.fetcher = allowing(&[&site.server, &other]);
    serve(&other, "/post", html(page("hijacked"))).await;
    site.serve("/post", redirect(&format!("{}/post", other.uri())))
        .await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::OtherSite
    );
    site.assert_keeps_excerpt(article);
}

/// Links often pass through a shortener or a feed service.
#[tokio::test]
async fn a_link_to_another_site_may_redirect() {
    let mut site = Site::new().await;
    let shortener = MockServer::start().await;
    let news = MockServer::start().await;
    site.fetcher = allowing(&[&site.server, &shortener, &news]);
    let short = format!("{}/s", shortener.uri());
    serve(&shortener, "/s", redirect(&format!("{}/post", news.uri()))).await;
    serve(&news, "/post", html(page("spiral"))).await;
    let entry = item("one", "Light", EXCERPT).replace("/post", &short);
    site.serve("/feed", feed_response(&rss(&entry))).await;
    site.subscribe("/feed").await.unwrap();
    let article = site.only_article();
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("spiral"));
}

#[tokio::test]
async fn an_entry_cannot_send_us_to_a_private_address() {
    let private = MockServer::start().await;
    serve(&private, "/post", html(page("router"))).await;
    let entry = item("one", "Light", EXCERPT).replace("/post", &format!("{}/post", private.uri()));
    let (site, _) = Site::subscribed(&rss(&entry)).await;
    let article = site.only_article();
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::Fetch(FetchError::BlockedAddress)
    );
    assert!(private.received_requests().await.unwrap().is_empty());
    site.assert_keeps_excerpt(article);
}

#[tokio::test]
async fn an_entry_without_a_link_has_no_page_to_load() {
    let entry = item("one", "Light", EXCERPT).replace("<link>/post</link>", "");
    let (site, _) = Site::subscribed(&rss(&entry)).await;
    let article = site.only_article();
    assert_error!(site.load(article).await.unwrap_err(), PipelineError::NoLink);
    site.assert_keeps_excerpt(article);
}

// At the same time

/// Tauri commands and `tokio::spawn` need this.
#[test]
fn the_futures_can_move_between_threads() {
    fn check<T: Send>(_: impl Fn(Uuid, &'static Fetcher, &'static Store) -> T) {}
    fn check_link<T: Send>(_: impl Fn(&'static Url, &'static Fetcher, &'static Store) -> T) {}
    check(refresh);
    fn check_page<T: Send>(_: impl Fn(Uuid, &'static Fetcher, &'static Pace, &'static Store) -> T) {
    }
    check_page(load_full);
    check_link(subscribe);
}

#[tokio::test]
async fn the_store_is_free_while_the_network_is_slow() {
    let (site, feed, article) = Site::with_excerpt().await;
    let slow = Duration::from_secs(2);
    site.reset().await;
    site.serve("/post", html(page("spiral")).set_delay(slow))
        .await;
    let edited = rss(&(item("one", "Light", EXCERPT) + &item("two", "Tide", "Low tide.")));
    site.serve("/feed", feed_response(&edited)).await;
    let started = Instant::now();
    let refreshing = async {
        let counts = site.refresh(feed).await.unwrap();
        assert_eq!(counts.created, 1);
        assert_eq!(site.store.latest(10).unwrap().len(), 2);
        assert!(started.elapsed() < slow, "the refresh waited for the page");
    };
    let (loaded, ()) = tokio::join!(site.load(article), refreshing);
    loaded.unwrap();
    assert!(site.text(article).contains("spiral"));
}

#[tokio::test]
async fn an_entry_edited_while_its_page_loads_makes_the_page_outdated() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.reset().await;
    let slow = Duration::from_millis(1_500);
    site.serve("/post", html(page("spiral")).set_delay(slow))
        .await;
    let edited = rss(&item("one", "Light", "The light is back, corrected."));
    site.serve("/feed", feed_response(&edited)).await;
    let (loaded, refreshed) = tokio::join!(site.load(article), site.refresh(feed));
    loaded.unwrap();
    assert_eq!(refreshed.unwrap().updated, 1);
    assert!(site.text(article).contains("spiral"));
    assert!(site.article(article).page_outdated);

    site.reset().await;
    site.serve("/post", html(page("spiral"))).await;
    site.load(article).await.unwrap();
    assert_eq!(site.hits("/post").await, 1);
    assert!(!site.article(article).page_outdated);
}

#[tokio::test]
async fn errors_do_not_repeat_the_link() {
    let site = Site::new().await;
    let error = site.subscribe("/feed?token=secret").await.unwrap_err();
    assert!(!format!("{error:?} {error}").contains("secret"));
}

// Where a page lands

#[tokio::test]
async fn a_page_that_lands_on_the_home_page_is_not_the_article() {
    for at in [
        "/?utm_source=gone",
        "/en/",
        "/pt-br",
        "/index.html",
        "/es/index.php",
    ] {
        let (site, _, article) = Site::with_excerpt().await;
        site.serve("/post", redirect(at)).await;
        // Even when its title would fit.
        let landing = at.split('?').next().unwrap();
        site.serve(landing, html(page("home"))).await;
        assert_error!(
            site.load(article).await.unwrap_err(),
            PipelineError::HomePage
        );
        site.assert_keeps_excerpt(article);
        let latest = site.store.latest(1).unwrap();
        assert_eq!(latest[0].title.as_deref(), Some("Light"));
    }
}

#[tokio::test]
async fn an_entry_about_the_home_page_can_be_loaded() {
    let entry = item("one", "Light", EXCERPT).replace("/post", "/");
    let (site, _) = Site::subscribed(&rss(&entry)).await;
    let article = site.only_article();
    site.serve("/", html(page("spiral"))).await;
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("spiral"));
}

#[tokio::test]
async fn a_page_that_lands_on_something_else_is_not_the_article() {
    for (at, title, canonical) in [
        ("/login?next=/post", "Sign in to your account", "/login"),
        ("/login?next=/post", "Inicia sesión - Pier", "/login"),
        // The page says itself that it is the home page.
        ("/start", "Light", "/"),
        ("/start", "Light", "/en/"),
        // The title says nothing, or even names the entry.
        ("/login", "Log in", "/login"),
        ("/login", "Log in - Pier", "/login"),
        ("/users/sign_in", "Light - Pier", "/users/sign_in"),
        (
            "/wp-login.php?redirect_to=5",
            "Log In \u{2039} Pier",
            "/wp-login.php",
        ),
        ("/app", "Get the app", "/app"),
        ("/404", "404", "/404"),
        ("/404.html", "Light - Pier", "/404.html"),
        // Nothing tells what it is, so the text of the feed is safer.
        ("/start", "Pier", "/start"),
        ("/start", "\u{706f}\u{53f0}", "/start"),
    ] {
        let (site, _, article) = Site::with_excerpt().await;
        site.serve("/post", redirect(at)).await;
        let landing = at.split('?').next().unwrap();
        site.serve(landing, html(page_titled(title, canonical)))
            .await;
        assert_error!(
            site.load(article).await.unwrap_err(),
            PipelineError::OtherPage
        );
        site.assert_keeps_excerpt(article);
    }
}

#[tokio::test]
async fn a_post_that_moved_within_its_site_is_kept() {
    for (at, title, canonical) in [
        ("/2026/12/returns", "The light returns", "/2026/12/returns"),
        // Another title, at the same name.
        ("/en/post", "A new keeper arrives", "/en/post"),
        ("/news/post.html", "A new keeper arrives", "/news/post.html"),
        // Another title and name, but the page says that it is the entry.
        ("/p/77", "A new keeper arrives", "/post"),
        // The address says what it is about.
        ("/the-light-is-back", "A new keeper arrives", "/p/77"),
        // The title says nothing, but the address has the number of a post.
        ("/p/77", "Pier", "/p/77"),
        ("/p/77", "\u{706f}\u{53f0}", "/p/77"),
        (
            "/p/77",
            "\u{706f}\u{53f0}\u{306e}\u{5149}\u{304c}\u{623b}\u{308b}",
            "/p/77",
        ),
        ("/index.php?id=77", "Pier", "/index.php?id=77"),
        ("/77-new", "Pier", "/77-new"),
        // Not another page at all.
        ("/post/", "Sign in to your account", "/post/"),
    ] {
        let (site, _, article) = Site::with_excerpt().await;
        site.serve("/post", redirect(at)).await;
        let landing = at.split('?').next().unwrap();
        site.serve(landing, html(page_titled(title, canonical)))
            .await;
        let loaded = site.load(article).await;
        assert!(loaded.is_ok(), "{at} {title}: {loaded:?}");
        assert!(site.text(article).contains("spiral"));
    }
}

/// Short titles, and those in scripts that do not separate words, are compared as a whole.
#[tokio::test]
async fn a_moved_post_with_the_same_title_is_kept() {
    for title in ["Go 2", "\u{706f}\u{53f0}"] {
        let (site, _) = Site::subscribed(&rss(&item("one", title, EXCERPT))).await;
        let article = site.only_article();
        site.serve("/post", redirect("/start")).await;
        let landing = page_titled(&format!("{title} | Pier"), "/start");
        site.serve("/start", html(landing)).await;
        let loaded = site.load(article).await;
        assert!(loaded.is_ok(), "{title}: {loaded:?}");
    }
}

/// A link to another site may lead anywhere, also to a login on a third one.
#[tokio::test]
async fn a_login_elsewhere_is_not_the_page_that_a_saved_excerpt_waits_for() {
    let mut site = Site::new().await;
    let (news, login) = (MockServer::start().await, MockServer::start().await);
    site.fetcher = allowing(&[&site.server, &news, &login]);
    let link = format!("{}/post", news.uri());
    let entry = item("one", "Light", EXCERPT).replace("/post", &link);
    site.serve("/feed", feed_response(&rss(&entry))).await;
    site.subscribe("/feed").await.unwrap();
    let article = site.only_article();
    let before = site.text(article);
    site.store.set_saved(article, true).unwrap();
    serve(&news, "/post", redirect(&format!("{}/in", login.uri()))).await;
    serve(&login, "/in", html(page("login"))).await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::OtherPage
    );
    assert_eq!(site.text(article), before);
    news.reset().await;
    serve(&news, "/post", html(page("spiral"))).await;
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("spiral"));
}

/// The feed and its posts redirect from the old address to the new one.
#[tokio::test]
async fn a_site_that_moved_keeps_its_pages() {
    let (mut site, feed, article) = Site::with_excerpt().await;
    let new = MockServer::start().await;
    let other = MockServer::start().await;
    site.fetcher = allowing(&[&site.server, &new, &other]);
    site.reset().await;
    let moved = |at: &str| redirect(&format!("{}{at}", new.uri()));
    site.serve("/feed", moved("/feed")).await;
    let old = item("one", "Light", EXCERPT).replace("/post", site.url("/post").as_str());
    serve(&new, "/feed", feed_response(&rss(&old))).await;
    serve(&new, "/post", html(page("spiral"))).await;
    serve(&new, "/", html(page("home"))).await;
    serve(&other, "/post", html(page("hijacked"))).await;

    site.serve("/post", moved("/post")).await;
    assert_error!(
        site.load(article).await.unwrap_err(),
        PipelineError::OtherSite
    );
    site.refresh(feed).await.unwrap();
    site.load(article).await.unwrap();
    assert!(site.text(article).contains("spiral"));

    // A third site is still refused, and so is the new home page.
    let link = site.url("/second").to_string();
    let second = item("two", "Tide", EXCERPT).replace("/post", &link);
    new.reset().await;
    serve(&new, "/feed", feed_response(&rss(&second))).await;
    serve(&new, "/", html(page("home"))).await;
    site.refresh(feed).await.unwrap();
    let latest = site.store.latest(10).unwrap();
    let mut second = latest.iter().filter(|a| a.title.as_deref() == Some("Tide"));
    let second = second.next().unwrap().id;
    site.reset().await;
    site.serve("/second", redirect(&format!("{}/post", other.uri())))
        .await;
    assert_error!(
        site.load(second).await.unwrap_err(),
        PipelineError::OtherSite
    );
    site.reset().await;
    site.serve("/second", redirect(&new.uri())).await;
    assert_error!(
        site.load(second).await.unwrap_err(),
        PipelineError::HomePage
    );
    site.assert_keeps_excerpt(second);
}

/// Only the address of the site is kept, because a feed's link may hold a token.
#[tokio::test]
async fn where_a_feed_moved_is_stored_without_its_path() {
    let mut site = Site::new().await;
    let new = MockServer::start().await;
    site.fetcher = allowing(&[&site.server, &new]);
    site.serve(
        "/feed",
        redirect(&format!("{}/private?token=secret", new.uri())),
    )
    .await;
    serve(&new, "/private", feed_response(&rss(""))).await;
    let feed = site.subscribe("/feed").await.unwrap();
    let moved_to = site.state(feed).moved_to.unwrap();
    assert_eq!(moved_to, Url::parse(&new.uri()).unwrap());

    site.reset().await;
    site.serve("/feed", feed_response(&rss(""))).await;
    site.refresh(feed).await.unwrap();
    assert_eq!(site.state(feed).moved_to, None);
}

/// Also when only the redirect has the token, which is then the address that links start from.
#[tokio::test]
async fn no_link_is_the_address_that_answered() {
    let site = Site::new().await;
    site.serve("/feed", redirect("/moved?token=secret")).await;
    let entry = "<item><title>One</title><link>#one</link>\
        <description>&lt;a href='#n'>Note&lt;/a></description></item>";
    site.serve("/moved", feed_response(&rss(entry))).await;
    let feed = site.subscribe("/feed").await.unwrap();
    let article = site.article(site.store.latest(1).unwrap()[0].id);
    assert_eq!(article.link, None);
    assert_eq!(plain_text(&article.blocks), "Note");
    assert!(!format!("{:?}", article.blocks).contains("secret"));
    let counts = site.refresh(feed).await.unwrap();
    assert_eq!((counts.unchanged, counts.updated), (1, 0));
}

// What is a page

#[tokio::test]
async fn only_html_is_read_as_a_page() {
    let pdf = [
        b"%PDF-1.7\n%".as_slice(),
        &[0xe2, 0xe3, 0xcf, 0xd3],
        &[b'x'; 2_000],
    ]
    .concat();
    let pdf_after_space = [b"\r\n ".as_slice(), &pdf].concat();
    let page = page("spiral").into_bytes();
    let zip = [b"PK\x03\x04\x14\x00".as_slice(), &[b'x'; 2_000]].concat();
    for (body, kind) in [
        (&pdf, Some("application/pdf")),
        (&page, Some("text/plain; charset=utf-8")),
        (&page, Some("application/octet-stream")),
        (&pdf, None),
        (&zip, None),
        (&pdf, Some("text/html")),
        (&pdf_after_space, Some("text/html")),
    ] {
        let (site, _, article) = Site::with_excerpt().await;
        site.serve("/post", raw(body, kind)).await;
        assert_error!(
            site.load(article).await.unwrap_err(),
            PipelineError::NotAPage
        );
        site.assert_keeps_excerpt(article);
    }
    for kind in [
        None,
        Some(""),
        Some("TEXT/HTML"),
        Some("application/xhtml+xml; charset=utf-8"),
    ] {
        let (site, _, article) = Site::with_excerpt().await;
        site.serve("/post", raw(&page, kind)).await;
        site.load(article).await.unwrap();
        assert!(site.text(article).contains("spiral"), "{kind:?}");
    }
}

fn raw(body: &[u8], kind: Option<&str>) -> ResponseTemplate {
    let response = ResponseTemplate::new(200);
    match kind {
        Some(kind) => response.set_body_raw(body, kind),
        None => response.set_body_bytes(body),
    }
}

// An entry that becomes another

#[tokio::test]
async fn an_id_that_is_used_for_another_story_keeps_both() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.reset().await;
    let slow = Duration::from_millis(800);
    site.serve("/post", html(page("spiral")).set_delay(slow))
        .await;
    site.serve("/tide", html(page("wooden"))).await;
    let other = entry("one", "Tide", "/tide", 27, "Low tide.");
    site.serve("/feed", feed_response(&rss(&other))).await;
    // The feed changes while the page of the first story loads.
    let (loaded, refreshed) = tokio::join!(site.load(article), site.refresh(feed));
    loaded.unwrap();
    assert_eq!(refreshed.unwrap().created, 1);
    assert!(site.text(article).contains("spiral"));

    let latest = site.store.latest(10).unwrap();
    assert_eq!(latest.len(), 2);
    let tide = latest.iter().find(|one| one.id != article).unwrap().id;
    assert_eq!(site.text(tide), "Low tide.");
    site.load(tide).await.unwrap();
    assert!(site.text(tide).contains("wooden"));
}

/// An entry without what is empty. `day` is a day of December.
fn entry(id: &str, title: &str, link: &str, day: usize, text: &str) -> String {
    let part = |name: &str, value: &str| match value {
        "" => String::new(),
        value => format!("<{name}>{value}</{name}>"),
    };
    let date = match day {
        0 => String::new(),
        day => format!("{day:02} Dec 2026 08:00:00 GMT"),
    };
    format!(
        "<item>{}{}{}{}{}</item>",
        part("guid", id),
        part("title", title),
        part("link", link),
        part("pubDate", &date),
        part("description", text)
    )
}

/// A feed that changes at each refresh: an edit, or a token in a link, never adds articles without
/// end, and stories that differ stay apart.
#[tokio::test]
async fn a_feed_that_always_changes_adds_no_articles_without_end() {
    type Feed = fn(usize) -> String;
    let token: Feed = |n| entry("id", &format!("Live {n}"), &format!("/p?s={n}"), 1, "Text.");
    let untitled: Feed = |n| entry("id", "", &format!("/p?s={n}"), 1 + n, "Text.");
    let slug: Feed = |n| {
        entry(
            "id",
            &format!("Live {n}"),
            &format!("/live-{n}"),
            1,
            "Text.",
        )
    };
    let live: Feed = |n| entry("id", &format!("Live {n}"), "/p", 1 + n, "Text.");
    let in_turn: Feed = |n| match n % 2 {
        0 => entry("id", "A", "/a", 1, "Text A."),
        _ => entry("id", "B", "/a", 2, "Text B."),
    };
    // Whether the first articles are saved, and how many there are after four more refreshes.
    let feeds: &[(&str, bool, usize, Feed)] = &[
        ("token", false, 1, |n| {
            entry("id", "Lamp", &format!("/p?s={n}"), 1, "Text.")
        }),
        ("token, no ID", false, 1, |n| {
            entry("", "Lamp", &format!("/p?s={n}"), 1, "Text.")
        }),
        ("token, new ID", false, 1, |n| {
            entry(&format!("id{n}"), "Lamp", &format!("/p?s={n}"), 1, "Text.")
        }),
        ("token, new title", false, 1, token),
        ("token, new title, saved", true, 2, token),
        ("token, no title, new date", false, 1, untitled),
        ("token, no title, new date, saved", true, 2, untitled),
        ("address from the title", false, 1, slug),
        ("address from the title, saved", true, 2, slug),
        ("live", false, 1, live),
        ("live, saved", true, 2, live),
        ("live, undated", true, 1, |n| {
            entry("id", &format!("Live {n}"), "/p", 0, "Text.")
        }),
        ("briefing", true, 1, |n| {
            entry("id", "Briefing", &format!("/b{n}"), 1 + n, "Text.")
        }),
        ("in turn, two links", true, 2, |n| match n % 2 {
            0 => entry("id", "A", "/a", 1, "Text A."),
            _ => entry("id", "B", "/b", 2, "Text B."),
        }),
        ("in turn, one link", false, 1, in_turn),
        ("in turn, one link, saved", true, 2, in_turn),
        ("podcast, no IDs", true, 7, |n| {
            let episode = |k: usize| entry("", "Show", "/show", 1 + k, &format!("About {k}."));
            (0..3 + n).map(episode).collect()
        }),
        ("podcast", true, 7, |n| {
            let episode = |k: usize| entry(&format!("ep{k}"), "Show", "/show", 1 + k, "About.");
            (n..3 + n).map(episode).collect()
        }),
        ("one ID, tokens", false, 2, |n| {
            let story = |k: usize| {
                entry(
                    "id",
                    &format!("S{k}"),
                    &format!("/s{k}?t={n}"),
                    1 + k,
                    "Text.",
                )
            };
            [story(0), story(1)].concat()
        }),
        ("the same", true, 1, |_| {
            entry("id", "Lamp", "/p", 1, "Text.")
        }),
    ];
    for &(case, is_saved, expected, feed_at) in feeds {
        let (site, feed) = Site::subscribed(&rss(&feed_at(0))).await;
        let first = site.store.latest(50).unwrap();
        for article in first.iter().filter(|_| is_saved) {
            site.store.set_saved(article.id, true).unwrap();
        }
        for n in 1..5 {
            site.reset().await;
            site.serve("/feed", feed_response(&rss(&feed_at(n)))).await;
            site.refresh(feed).await.unwrap();
        }
        assert_eq!(site.store.latest(50).unwrap().len(), expected, "{case}");
    }
}

/// With the same title and date to the second, and no ID.
#[tokio::test]
async fn posts_of_one_refresh_that_differ_in_the_query_stay_apart() {
    let post = |n: usize| entry("", "Photo", &format!("/?p={n}"), 1, &format!("Photo {n}."));
    for posts in [vec![1, 2], vec![2, 1], vec![3, 2, 1]] {
        let (site, feed) = Site::subscribed(&rss(&post(1))).await;
        let first = site.only_article();
        site.reset().await;
        let all: String = posts.iter().map(|n| post(*n)).collect();
        site.serve("/feed", feed_response(&rss(&all))).await;
        assert_eq!(
            site.refresh(feed).await.unwrap().created as usize,
            posts.len() - 1
        );
        assert_eq!(site.text(first), "Photo 1.");
        assert_eq!(
            site.refresh(feed).await.unwrap().unchanged as usize,
            posts.len()
        );
        assert_eq!(site.store.latest(10).unwrap().len(), posts.len());
    }
}

// Two refreshes at once

/// The slow one started first and brings the older feed, so its entries win.
#[tokio::test]
async fn an_older_refresh_that_ends_last_does_not_hide_the_newer_feed() {
    let (site, feed, article) = Site::with_excerpt().await;
    let answer = |text: &str, tag: &str| {
        feed_response(&rss(&item("one", "Light", text)))
            .insert_header("etag", tag)
            .insert_header("last-modified", "Sat, 26 Dec 2026 10:00:00 GMT")
    };
    site.reset().await;
    let slow = Duration::from_millis(800);
    Mock::given(path("/feed"))
        .respond_with(answer("The light is old.", "\"old\"").set_delay(slow))
        .up_to_n_times(1)
        .mount(&site.server)
        .await;
    site.serve("/feed", answer("The light is new.", "\"new\""))
        .await;
    let second = async {
        // The first has to reach the server first.
        tokio::time::sleep(slow / 4).await;
        site.refresh(feed).await
    };
    let (first, second) = tokio::join!(site.refresh(feed), second);
    first.unwrap();
    second.unwrap();
    assert_eq!(site.text(article), "The light is old.");
    let state = site.state(feed);
    assert_eq!((state.etag, state.last_modified), (None, None));

    // So the next one reads everything.
    site.refresh(feed).await.unwrap();
    assert_eq!(site.text(article), "The light is new.");
    assert_eq!(site.state(feed).etag.as_deref(), Some("\"new\""));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everything_works_on_several_threads() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.serve("/post", html(page("spiral"))).await;
    let (loaded, refreshed) = tokio::join!(site.load(article), site.refresh(feed));
    loaded.unwrap();
    refreshed.unwrap();
    assert!(site.text(article).contains("spiral"));
}

// How much a feed may bring

/// An entry that takes about `size` bytes in the database.
fn large_item(feed: Uuid, key: &str, size: usize) -> NewItem {
    let text = "a".repeat(size / 2);
    let kind = BlockKind::Paragraph {
        text: vec![Inline::Text(text.clone())],
    };
    NewItem {
        feed_id: feed,
        item_key: key.into(),
        link: None,
        metadata: Metadata::default(),
        tags: vec![],
        blocks: vec![Block { id: 0, kind }],
        text,
        is_excerpt: false,
        lacks_pictures: false,
        discussion: None,
        points: None,
        audio: None,
        origin: None,
    }
}

#[tokio::test]
async fn a_feed_that_brings_too_much_waits_until_the_next_day() {
    let (site, feed, article) = Site::with_excerpt().await;
    site.fill(feed, 49_900_000);
    let long = "word ".repeat(20_000);
    let edited = item("one", "Light", "The light is out.");
    let feed_text = rss(&(edited + &item("two", "Tide", &long)));
    site.reset().await;
    site.serve(
        "/feed",
        feed_response(&feed_text).insert_header("etag", "\"v2\""),
    )
    .await;

    // The small edit fits, the long entry does not.
    let counts = site.refresh(feed).await.unwrap();
    assert_eq!((counts.created, counts.updated), (0, 1));
    assert_eq!(site.text(article), "The light is out.");
    assert_eq!(site.store.latest(100).unwrap().len(), 2);
    // An ETag would hide the entry behind a 304.
    assert_eq!(site.state(feed).etag, None);
    // Other feeds are not affected.
    site.serve("/other", feed_response(&feed_text)).await;
    site.subscribe("/other").await.unwrap();
    assert_eq!(site.store.latest(100).unwrap().len(), 4);

    let day_ago = Timestamp::now() - SignedDuration::from_hours(25);
    site.database()
        .execute(
            "UPDATE recent_content SET saved_at = ?1",
            [format!("{day_ago:.9}")],
        )
        .unwrap();
    assert_eq!(site.refresh(feed).await.unwrap().created, 1);
    assert_eq!(site.store.latest(100).unwrap().len(), 5);
    assert_eq!(site.state(feed).etag.as_deref(), Some("\"v2\""));
}

/// Small entries that grow later would otherwise get around the limit.
#[tokio::test]
async fn an_edit_counts_once_and_only_until_it_is_too_much() {
    let (site, feed, _) = Site::with_excerpt().await;
    let save = |key: &str, size| site.store.save_item(large_item(feed, key, size)).unwrap();
    site.fill(feed, 48_000_000);
    for key in ["a", "f"] {
        save(key, 100);
    }
    for size in [1_000_000, 1_500_000] {
        assert!(matches!(save("a", size), Saved::Updated(_)));
    }
    assert_eq!(save("f", 1_000_000), Saved::LeftOut);
    // What is unchanged stays so.
    assert!(matches!(save("f", 100), Saved::Unchanged(_)));
}

// What the review found untested

#[tokio::test]
async fn a_feed_that_cannot_be_reached_waits_longer_each_time() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = gone.local_addr().unwrap();
    drop(gone);
    let fetcher = Fetcher::new(HashSet::from([("127.0.0.1".to_owned(), address.port())]));
    site.database()
        .execute(
            "UPDATE feed SET url = ?1",
            [format!("http://{address}/feed")],
        )
        .unwrap();
    for (failures, wait) in [(1, 30 * MINUTE), (2, HOUR)] {
        assert_error!(
            refresh(feed, &fetcher, &site.store).await.unwrap_err(),
            PipelineError::Fetch(FetchError::Network)
        );
        assert_eq!(site.state(feed).failures, failures);
        assert_waits(&site.state(feed), wait);
    }
}

#[tokio::test]
async fn a_failure_while_offline_is_forgiven() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let before = FetchState {
        failures: 2,
        etag: Some("\"v1\"".into()),
        ..site.state(feed)
    };
    site.store.set_fetch_state(feed, &before).unwrap();
    site.reset().await;
    let broken = ResponseTemplate::new(200).insert_header("content-encoding", "zstd");
    site.serve("/feed", broken).await;
    let refreshed = site.refresh(feed).await;
    assert!(!was_reached(&refreshed));
    assert_eq!(site.state(feed).failures, 3);
    forgive_failure(feed, &site.store).unwrap();
    let state = site.state(feed);
    assert_eq!((state.failures, state.etag), (2, before.etag));
    assert_eq!(state.last_error, Some(FeedError::Network));
    assert_waits(&site.state(feed), 5 * MINUTE);
}

/// The user may follow it again just after it failed.
#[tokio::test]
async fn a_feed_without_a_failure_has_none_to_forgive() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    site.store
        .set_fetch_state(feed, &FetchState::default())
        .unwrap();
    forgive_failure(feed, &site.store).unwrap();
    assert_eq!(site.state(feed), FetchState::default());
}

#[test]
fn an_answer_that_is_an_error_still_reached_the_feed() {
    for error in [FetchError::Network, FetchError::Timeout] {
        assert!(!was_reached(&Err(error.into())), "{error:?}");
    }
    for error in [FetchError::Status(503), FetchError::BlockedAddress] {
        assert!(was_reached(&Err(error.into())), "{error:?}");
    }
    assert!(was_reached(&Ok(Default::default())));
}

#[tokio::test]
async fn an_unchanged_feed_ends_a_row_of_failures() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let state = FetchState {
        failures: 5,
        ..FetchState::default()
    };
    site.store.set_fetch_state(feed, &state).unwrap();
    site.reset().await;
    site.serve("/feed", ResponseTemplate::new(304)).await;
    site.refresh(feed).await.unwrap();
    assert_eq!(site.state(feed).failures, 0);
    assert_waits(&site.state(feed), 30 * MINUTE);
}

/// Makes it a feed that failed for so long that it stopped.
async fn stop(site: &Site, feed: Uuid) -> FetchState {
    let ago = |days: i64| Some(Timestamp::now() - SignedDuration::from_hours(24 * days));
    let state = FetchState {
        failures: 12,
        last_error: Some(FeedError::NotFound),
        failing: Failing {
            since: ago(40),
            days: 12,
            gone_days: 2,
            counted_at: ago(1),
        },
        stopped_at: ago(3),
        ..site.state(feed)
    };
    site.store.set_fetch_state(feed, &state).unwrap();
    site.reset().await;
    state
}

#[tokio::test]
async fn a_success_clears_what_was_counted() {
    // A stopped feed comes back with an entry that is known.
    let old = rss("<item><title>Old</title><guid>1</guid></item>");
    let (site, feed) = Site::subscribed(&old).await;
    // "Not changed" is no success of a feed that stopped: see `a_304_does_not_bring_it_back`.
    for (works, is_stopped) in [
        (feed_response(&old), true),
        (ResponseTemplate::new(304), false),
    ] {
        let mut state = stop(&site, feed).await;
        state.stopped_at.take_if(|_| !is_stopped);
        site.store.set_fetch_state(feed, &state).unwrap();
        site.serve("/feed", works).await;
        site.refresh(feed).await.unwrap();
        let state = site.state(feed);
        assert_eq!((state.failing, state.stopped_at), Default::default());
        assert_eq!((state.failures, state.last_error), (0, None));
    }
}

#[tokio::test]
async fn a_failure_keeps_what_was_counted() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let before = stop(&site, feed).await;
    site.serve("/feed", ResponseTemplate::new(410)).await;
    site.refresh(feed).await.unwrap_err();
    forgive_failure(feed, &site.store).unwrap();
    let state = site.state(feed);
    assert_eq!(state.last_error, Some(FeedError::Gone));
    assert_eq!(state.failing, before.failing);
    assert_eq!(state.stopped_at, before.stopped_at);
}

/// It started from the state of the feed that stopped, and ends after the user followed it again.
#[tokio::test]
async fn an_old_failure_does_not_stop_a_feed_that_starts_anew() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    stop(&site, feed).await;
    let again = Store::open(&site.folder.join("test.db")).unwrap();
    let link = site.url("/feed");
    let answer = move |_: &wiremock::Request| {
        again.remove_feed(feed).unwrap();
        again.add_feed(&link, "Harbour", None).unwrap();
        ResponseTemplate::new(500)
    };
    let mock = Mock::given(path("/feed")).respond_with(answer);
    mock.mount(&site.server).await;
    site.refresh(feed).await.unwrap_err();
    let state = site.state(feed);
    assert_eq!((state.failing, state.stopped_at), Default::default());
    assert_eq!(state.last_error, Some(FeedError::Server));
    assert_eq!(state.failures, 1);
    assert_waits(&state, 30 * MINUTE);
}

/// The items may be a mix of both answers, so the next fetch has to read everything.
#[tokio::test]
async fn a_failure_forgets_the_etag_of_a_fetch_that_ended_meanwhile() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    let other = FetchState {
        etag: Some("\"new\"".into()),
        last_modified: Some("today".into()),
        ..site.state(feed)
    };
    site.reset().await;
    let store = Store::open(&site.folder.join("test.db")).unwrap();
    let answer = move |_: &wiremock::Request| {
        store.set_fetch_state(feed, &other).unwrap();
        ResponseTemplate::new(500)
    };
    let mock = Mock::given(path("/feed")).respond_with(answer);
    mock.mount(&site.server).await;
    site.refresh(feed).await.unwrap_err();
    let state = site.state(feed);
    assert_eq!((state.etag, state.last_modified), (None, None));
    assert_eq!(state.failures, 1);
}

#[tokio::test]
async fn an_etag_is_stored_only_after_the_items() {
    let (site, feed) = Site::subscribed(&rss("")).await;
    site.database()
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON item BEGIN SELECT RAISE(ABORT, 'full'); END",
        )
        .unwrap();
    site.reset().await;
    let answer = feed_response(&rss(&item("one", "Light", EXCERPT)));
    site.serve("/feed", answer.insert_header("etag", "\"v1\""))
        .await;
    assert_error!(
        site.refresh(feed).await.unwrap_err(),
        PipelineError::Store(StoreError::Database(_))
    );
    assert_eq!(site.state(feed).etag, None);
}

#[tokio::test]
async fn a_declared_feed_that_fails_says_why() {
    let site = Site::new().await;
    site.serve("/", html(feed_link("/paid"))).await;
    site.serve("/paid", ResponseTemplate::new(503)).await;
    assert_error!(
        site.subscribe("/").await.unwrap_err(),
        PipelineError::Fetch(FetchError::Status(503))
    );
    // A guess that fails says nothing.
    site.reset().await;
    site.serve("/", html("<p>Hi")).await;
    assert_error!(
        site.subscribe("/").await.unwrap_err(),
        PipelineError::Source(SourceError::NotAFeed)
    );
}

#[test]
fn a_feed_is_due_when_its_time_came_or_makes_no_sense() {
    let now = Timestamp::now();
    let at = |next_at| FetchState {
        next_at,
        ..FetchState::default()
    };
    let hours = |hours| at(Some(now + SignedDuration::from_hours(hours)));
    for due in [at(None), hours(0), hours(-1), hours(25), hours(600_000)] {
        assert!(is_due(&due, now), "{due:?}");
    }
    for later in [hours(1), hours(24)] {
        assert!(!is_due(&later, now), "{later:?}");
    }
    let paused = |hours| FetchState {
        paused_until: Some(now + SignedDuration::from_hours(hours)),
        ..FetchState::default()
    };
    assert!(is_paused(&paused(1), now) && is_paused(&paused(24), now));
    assert!(!is_paused(&paused(-1), now) && !is_paused(&paused(25), now));
}

/// Three stories, the second undated, as a feed lists them. `link` gives the page of each.
fn stories(id: &str, link: fn(&str) -> String) -> [String; 3] {
    [("a", Some("21")), ("b", None), ("c", Some("23"))].map(|(name, day)| {
        let date = day.map_or(String::new(), |day| {
            format!("<pubDate>{day} Dec 2026 08:00:00 GMT</pubDate>")
        });
        let link = link(name);
        format!(
            "<item>{id}<title>Story {name}</title><link>{link}</link>{date}
             <description>Text of {name}</description></item>"
        )
    })
}

#[tokio::test]
async fn stories_with_one_id_or_link_are_neither_lost_nor_doubled() {
    let shared_id = r#"<guid isPermaLink="false">same</guid>"#;
    let own_page: fn(&str) -> String = |name| format!("https://news.example/{name}");
    let one_page: fn(&str) -> String = |_| "https://news.example/".into();
    for (case, id, link) in [
        ("one ID", shared_id, own_page),
        ("one ID and one link", shared_id, one_page),
        ("one link and no ID", "", one_page),
    ] {
        let [a, b, c] = stories(id, link);
        let all = rss(&[&*a, &b, &c].concat());
        let (site, feed) = Site::subscribed(&all).await;
        let ids = || -> HashSet<Uuid> {
            let latest = site.store.latest(100).unwrap();
            latest.iter().map(|one| one.id).collect()
        };
        let first = ids();
        assert_eq!(first.len(), 3, "{case}");

        // Together, one at a time, in another order, and together again.
        let alone = [&a, &b, &b, &c, &c, &b, &a].map(|story| rss(story));
        let turned = rss(&[&*c, &b, &a].concat());
        let refreshes = [vec![all.clone(); 3], alone.to_vec(), vec![turned, all]].concat();
        for (n, xml) in refreshes.iter().enumerate() {
            site.reset().await;
            site.serve("/feed", feed_response(xml)).await;
            let refresh = site.refresh(feed).await.unwrap();
            assert_eq!((refresh.created, refresh.updated), (0, 0), "{case}, {n}");
            assert_eq!(ids(), first, "{case}, {n}");
            for id in &first {
                let article = site.article(*id);
                let title = article.metadata.title.unwrap().value;
                let name = title.strip_prefix("Story ").unwrap();
                assert_eq!(article.link.unwrap().as_str(), link(name), "{case}, {n}");
                assert_eq!(site.text(*id), format!("Text of {name}"), "{case}, {n}");
            }
        }
    }
}
