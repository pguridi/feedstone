//! A look at a feed that nobody follows, against a local server.

mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use common::{TestStore, url};
use feedstone_core::fetch::{FetchError, Fetcher};
use feedstone_core::pipeline::{Look, Pace, PipelineError, Refresher};
use feedstone_core::sources::Sources;
use feedstone_core::store::FetchState;
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Value;
use url::Url;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A site on this computer that the app may ask, and an app that follows nothing.
struct Site {
    server: MockServer,
    t: TestStore,
    refresher: Refresher,
}

impl Site {
    async fn new() -> Site {
        Self::with_limit(None).await
    }

    /// `limit` is the time limit of a request, when it is not the usual one.
    async fn with_limit(limit: Option<Duration>) -> Site {
        // Not from the pool of the library, whose servers may still get requests of another test.
        let server = MockServer::builder().start().await;
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let fetcher = Fetcher::new(HashSet::from([place]));
        let fetcher = match limit {
            // This host may still use http.
            Some(limit) => fetcher.https_only(limit),
            None => fetcher,
        };
        let t = TestStore::new();
        let refresher = Refresher::new(
            Arc::new(t.reopened()),
            Arc::new(fetcher),
            Arc::new(Sources::built_in()),
            Arc::new(Pace::new()),
        );
        Site {
            server,
            t,
            refresher,
        }
    }

    async fn serving(items: &str) -> Site {
        let site = Site::new().await;
        site.serve("/feed", feed(items)).await;
        site
    }

    async fn serve(&self, at: &str, answer: ResponseTemplate) {
        let mock = Mock::given(path(at)).respond_with(answer);
        mock.mount(&self.server).await;
    }

    fn url(&self, at: &str) -> Url {
        url(&self.server.uri()).join(at).unwrap()
    }

    async fn look(&self) -> Result<Look, PipelineError> {
        self.refresher.look(&self.url("/feed")).await
    }

    async fn titles(&self) -> Vec<String> {
        let entries = self.look().await.unwrap().entries;
        entries.into_iter().map(|entry| entry.title).collect()
    }

    async fn hits(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    /// Every row of every table.
    fn all(&self) -> Vec<(String, Vec<Vec<Value>>)> {
        let sql = self.t.sql();
        let names = "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name";
        let mut names = sql.prepare(names).unwrap();
        let names = names.query_map([], |row| row.get(0)).unwrap();
        let names: Vec<String> = names.map(Result::unwrap).collect();
        let rows = |name: &String| {
            let mut all = sql.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
            let count = all.column_count();
            let rows = all.query_map([], |row| (0..count).map(|n| row.get(n)).collect());
            rows.unwrap().map(Result::unwrap).collect()
        };
        names
            .iter()
            .map(|name| (name.clone(), rows(name)))
            .collect()
    }
}

fn feed(items: &str) -> ResponseTemplate {
    let feed = format!("<rss version=\"2.0\"><channel><title>Pier</title>{items}</channel></rss>");
    ResponseTemplate::new(200).set_body_raw(feed, "application/rss+xml")
}

fn item(title: &str, day: u32) -> String {
    format!(
        "<item><title>{title}</title><link>https://pier.example/{day}</link>\
         <pubDate>{day:02} Mar 2024 10:00:00 GMT</pubDate>\
         <description>Text</description></item>"
    )
}

#[tokio::test]
async fn a_look_has_the_five_newest_titles() {
    // The oldest first, as some podcasts have them.
    let items: String = (1..=9)
        .map(|day| item(&format!("Day {day}"), day))
        .collect();
    let look = Site::serving(&items).await;
    let look = look.look().await.unwrap();
    assert_eq!(look.title, "Pier");
    assert_eq!(look.url.path(), "/feed");
    let titles: Vec<_> = look.entries.iter().map(|entry| &*entry.title).collect();
    assert_eq!(titles, ["Day 9", "Day 8", "Day 7", "Day 6", "Day 5"]);
    let newest: Timestamp = "2024-03-09T10:00:00Z".parse().unwrap();
    assert_eq!(look.entries[0].published, Some(newest));
}

#[tokio::test]
async fn a_date_can_be_missing_and_is_never_in_the_future() {
    let future = "<item><title>Late</title><pubDate>01 Mar 2999 10:00:00 GMT</pubDate></item>";
    let site = Site::serving(&format!("<item><title>None</title></item>{future}")).await;
    let look = site.look().await.unwrap();
    let dates: Vec<_> = look.entries.iter().map(|entry| entry.published).collect();
    assert_eq!(dates[0], None);
    assert!(dates[1].unwrap() <= Timestamp::now());
}

#[tokio::test]
async fn titles_are_plain_text() {
    let long = "x".repeat(10_000);
    let family = "👨‍👩‍👧".repeat(100);
    let texts = [
        "<title>&lt;b&gt;Not&lt;/b&gt; bold</title>".to_owned(),
        // Would read "photo_exe.jpg".
        "<title>photo_\u{202e}gpj.exe\u{202d}\u{2066}\u{200f}</title>".to_owned(),
        format!("<title>{long}</title>"),
        "<title> \u{a0}\n </title><description>&lt;p&gt;First &lt;a href='https://a.example'&gt;words&lt;/a&gt;&lt;/p&gt;</description>".to_owned(),
        format!("<title>{family}</title>"),
    ];
    let items = texts.map(|text| format!("<item>{text}</item>")).concat();
    let titles = Site::serving(&items).await.titles().await;
    assert_eq!(titles[0], "<b>Not</b> bold");
    assert_eq!(titles[1], "photo_gpj.exe");
    assert_eq!(titles[2], "x".repeat(200));
    assert_eq!(titles[3], "First words");
    // No half of an emoji.
    assert_eq!(titles[4], "👨‍👩‍👧".repeat(40));
}

#[tokio::test]
async fn an_entry_that_says_nothing_has_no_title() {
    let site = Site::serving("<item><title>\u{202e} \u{200b}</title><guid>1</guid></item>").await;
    assert_eq!(site.titles().await, [""]);
}

/// Also when it fails, and when the feed is followed.
#[tokio::test]
async fn a_look_stores_nothing() {
    let site = Site::serving(&item("One", 1)).await;
    let id = site.t.store.add_feed(&site.url("/feed"), "Pier", None);
    let failing = FetchState {
        failures: 3,
        etag: Some("\"1\"".into()),
        ..FetchState::default()
    };
    site.t.store.set_fetch_state(id.unwrap(), &failing).unwrap();
    let before = site.all();
    assert!(before.len() > 10);
    site.look().await.unwrap();
    for at in ["/gone", "/feed-that-is-not-there"] {
        assert!(site.refresher.look(&site.url(at)).await.is_err());
    }
    assert!(site.all() == before);
    // Or the site could answer that nothing changed.
    let requests = site.server.received_requests().await.unwrap();
    assert!(!requests[0].headers.contains_key("if-none-match"));
}

#[tokio::test]
async fn a_look_never_reaches_a_private_address() {
    let site = Site::new().await;
    let other = MockServer::builder().start().await;
    Mock::given(path("/feed"))
        .respond_with(feed(""))
        .mount(&other)
        .await;
    let private = format!("{}/feed", other.uri());
    let to = |link: &str| ResponseTemplate::new(302).insert_header("location", link);
    site.serve("/feed", to(&private)).await;
    site.serve("/file", to("file:///etc/passwd")).await;
    let blocked = PipelineError::Fetch(FetchError::BlockedAddress).to_string();
    for link in [site.url("/feed"), url(&private)] {
        assert_eq!(
            site.refresher.look(&link).await.err().unwrap().to_string(),
            blocked
        );
    }
    assert!(site.refresher.look(&site.url("/file")).await.is_err());
    assert!(other.received_requests().await.unwrap().is_empty());
}

/// The user may have allowed the host for the feed that they follow. A look is not for that feed.
#[tokio::test]
async fn a_look_uses_no_permission_of_a_feed() {
    let site = Site::new().await;
    let other = MockServer::builder().start().await;
    let link = url(&format!("{}/feed", other.uri()));
    let id = site.t.store.add_feed(&link, "Home", None).unwrap();
    let port = other.address().port();
    site.t.store.allow_host(id, "127.0.0.1", port).unwrap();
    let look = site.refresher.look(&link).await;
    assert!(matches!(
        look,
        Err(PipelineError::Fetch(FetchError::BlockedAddress))
    ));
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_host_that_wants_a_pause_is_left_alone() {
    let site = Site::new().await;
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "3600");
    site.serve("/feed", busy).await;
    let first = site.look().await;
    assert!(matches!(
        first,
        Err(PipelineError::Fetch(FetchError::Status(429)))
    ));
    // Also for another feed there.
    for at in ["/feed", "/other"] {
        let look = site.refresher.look(&site.url(at)).await;
        assert!(matches!(
            look,
            Err(PipelineError::Fetch(FetchError::Status(429)))
        ));
    }
    assert_eq!(site.hits().await, 1);
}

/// It may have said so before the app started, and be stored in another spelling.
#[tokio::test]
async fn a_followed_feed_that_wants_a_pause_is_left_alone() {
    let site = Site::serving("").await;
    let id = site
        .t
        .store
        .add_feed(&site.url("/feed/"), "Pier", None)
        .unwrap();
    let paused = FetchState {
        paused_until: Some(Timestamp::now() + SignedDuration::from_hours(1)),
        ..FetchState::default()
    };
    site.t.store.set_fetch_state(id, &paused).unwrap();
    assert!(matches!(
        site.look().await,
        Err(PipelineError::Fetch(FetchError::Status(429)))
    ));
    assert_eq!(site.hits().await, 0);
}

#[tokio::test]
async fn a_site_that_hangs_ends_in_a_timeout() {
    let site = Site::with_limit(Some(Duration::from_millis(200))).await;
    let never = feed("").set_delay(Duration::from_secs(600));
    site.serve("/feed", never).await;
    let look = site.look().await;
    assert!(matches!(
        look,
        Err(PipelineError::Fetch(FetchError::Timeout))
    ));
}

#[tokio::test]
async fn what_is_no_feed_has_no_look() {
    let site = Site::new().await;
    let page = ResponseTemplate::new(200).set_body_raw("<p>Log in", "text/html");
    site.serve("/feed", page).await;
    assert!(matches!(site.look().await, Err(PipelineError::Source(_))));
}

#[tokio::test]
async fn a_page_of_a_service_that_allows_only_feeds_is_not_asked() {
    let site = Site::new().await;
    let look = site
        .refresher
        .look(&url("https://medium.com/@name/post"))
        .await;
    assert!(matches!(look, Err(PipelineError::PagesNotAllowed)));
}
