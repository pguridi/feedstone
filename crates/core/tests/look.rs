//! A look at a feed that nobody follows, and another feed for one that stopped, against a local server.

mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use common::{TestStore, url};
use feedstone_core::fetch::{FetchError, Fetcher};
use feedstone_core::pipeline::{Look, Pace, PipelineError, Refresher, Which, is_due};
use feedstone_core::sources::Sources;
use feedstone_core::store::{FeedError, FetchState, StoreError};
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Value;
use tokio::task::JoinSet;
use url::Url;
use uuid::Uuid;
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

/// Such as one that is asked by many clicks on "Try again".
#[tokio::test]
async fn a_host_that_says_too_many_rests_for_a_while_without_a_time_too() {
    let busy = || ResponseTemplate::new(429);
    for answer in [busy(), busy().insert_header("retry-after", "0")] {
        let (site, dead) = Site::with_page(page("")).await;
        site.serve("/feed", answer).await;
        for _ in 0..20 {
            let error = site.look().await.err().unwrap();
            assert!(matches!(
                error,
                PipelineError::Fetch(FetchError::Status(429))
            ));
        }
        assert_eq!(site.hits().await, 1);
        assert!(site.refresher.find_on_site(dead).await.is_err());
        assert_eq!(site.hits().await, 1);
    }
    // The same after a click on Replace.
    let (site, dead) = Site::with_page(page("")).await;
    site.serve("/new", busy()).await;
    for _ in 0..5 {
        let replaced = site.refresher.replace(dead, &site.url("/new")).await;
        assert!(replaced.is_err());
    }
    assert_eq!(site.hits().await, 1);
}

// Another feed for one that stopped

/// With a token, which nobody else may see.
const DEAD: &str = "/old.xml?token=s3cr3t-0123456789abcdef";

fn page(links: &str) -> ResponseTemplate {
    let page = format!("<html><head><title>Pier</title>{links}</head><body>Hello</body></html>");
    ResponseTemplate::new(200).set_body_raw(page, "text/html")
}

fn names(feed: &str) -> String {
    format!("<link rel=\"alternate\" type=\"application/rss+xml\" href=\"{feed}\">")
}

/// Sends the reader on to a server that they may not reach.
fn leads_home() -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:1/feed")
}

impl Site {
    /// A site with this page, and a feed of it that stopped.
    async fn with_page(answer: ResponseTemplate) -> (Site, Uuid) {
        let site = Site::new().await;
        site.serve("/", answer).await;
        let dead = site.dead(&site.url(DEAD));
        (site, dead)
    }

    fn dead(&self, link: &Url) -> Uuid {
        let home = self.url("/");
        let dead = self.t.store.add_feed(link, "Old", Some(&home)).unwrap();
        self.t.stop(dead, common::days_ago(1));
        dead
    }

    /// The path of the feed that is found.
    async fn found(&self, dead: Uuid) -> Option<String> {
        let found = self.refresher.find_on_site(dead).await.unwrap();
        found.map(|look| look.url.path().to_owned())
    }

    /// Whether the site names a feed, but none that can be used.
    async fn names_no_use(&self, dead: Uuid) -> bool {
        let found = self.refresher.find_on_site(dead).await;
        matches!(found, Err(PipelineError::Source(_)))
    }

    async fn asked(&self) -> Vec<String> {
        let requests = self.server.received_requests().await.unwrap();
        requests.iter().map(|one| one.url.path().into()).collect()
    }

    fn followed(&self) -> Vec<Uuid> {
        let feeds = self.t.store.feeds().unwrap();
        feeds.into_iter().map(|feed| feed.id).collect()
    }
}

#[tokio::test]
async fn the_first_feed_that_the_site_names_and_that_works_is_found() {
    let (site, dead) = Site::with_page(page(&(names("/gone") + &names("/new")))).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let before = site.all();
    let look = site.refresher.find_on_site(dead).await.unwrap().unwrap();
    assert_eq!((&*look.title, look.url.path()), ("Pier", "/new"));
    assert_eq!(site.asked().await, ["/", "/gone", "/new"]);
    assert_eq!(site.all(), before, "nothing from it was saved");
}

#[tokio::test]
async fn the_dead_feed_itself_is_no_find_and_is_not_asked() {
    let (site, dead) = Site::with_page(page(&names(DEAD))).await;
    site.serve("/old.xml", feed(&item("One", 1))).await;
    assert_eq!(site.found(dead).await, None);
    assert_eq!(site.asked().await, ["/"]);
}

/// The UI says that the site names the feed.
#[tokio::test]
async fn a_feed_that_the_site_does_not_name_is_not_offered() {
    let (site, dead) = Site::with_page(page("")).await;
    site.serve("/feed", feed(&item("One", 1))).await;
    assert_eq!(site.found(dead).await, None);
    assert_eq!(site.asked().await, ["/"]);
}

#[tokio::test]
async fn a_site_cannot_lead_to_a_private_network() {
    let links = names("http://127.0.0.1:1/feed") + &names("http://localhost:1/feed") + &names("/r");
    let (site, dead) = Site::with_page(page(&links)).await;
    site.serve("/r", leads_home()).await;
    assert!(site.names_no_use(dead).await);

    let (site, dead) = Site::with_page(leads_home()).await;
    let found = site.refresher.find_on_site(dead).await;
    let error = found.err().unwrap();
    assert!(matches!(
        error,
        PipelineError::Fetch(FetchError::BlockedAddress)
    ));
}

#[tokio::test]
async fn a_site_that_names_many_feeds_gets_few_requests() {
    let links: String = (0..500).map(|n| names(&format!("/feed-{n}"))).collect();
    let (site, dead) = Site::with_page(page(&(names("file:///etc/passwd") + &links))).await;
    assert!(site.names_no_use(dead).await);
    let asked = site.asked().await;
    assert_eq!(asked.len(), 6);
    assert!(asked[1..].iter().all(|path| path.starts_with("/feed-")));
}

#[tokio::test]
async fn a_feed_on_http_never_replaces_one_on_https() {
    let (site, _) = Site::with_page(page(&names("/new"))).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let safe = site.dead(&url("https://dead.example/feed"));
    assert!(site.names_no_use(safe).await);
    assert_eq!(site.asked().await, ["/"]);
}

#[tokio::test]
async fn the_site_never_sees_the_address_of_the_dead_feed() {
    let (site, dead) = Site::with_page(page(&names("/new"))).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let link = site
        .refresher
        .find_on_site(dead)
        .await
        .unwrap()
        .unwrap()
        .url;
    site.refresher.replace(dead, &link).await.unwrap();
    let requests = site.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    for request in requests {
        let all = format!("{} {:?}", request.url, request.headers);
        assert!(!all.contains("s3cr3t") && !all.contains("old.xml"), "{all}");
        assert!(!request.headers.contains_key("referer"));
    }
}

#[tokio::test]
async fn only_the_site_of_a_stopped_feed_is_asked() {
    let (site, _) = Site::with_page(page(&names("/new"))).await;
    let home = site.url("/");
    let link = url("http://works.example/feed");
    let works = site.t.store.add_feed(&link, "Works", Some(&home)).unwrap();
    let alone = site.t.new_feed("alone");
    site.t.stop(alone, common::days_ago(1));
    let removed = site.dead(&url("http://removed.example/feed"));
    site.t.store.remove_feed(removed).unwrap();
    for feed in [works, alone, removed, Uuid::now_v7()] {
        let found = site.refresher.find_on_site(feed).await;
        assert!(matches!(
            found.err(),
            Some(PipelineError::Store(StoreError::NotFound))
        ));
    }
    assert_eq!(site.hits().await, 0);
}

/// "No other feed was found" would be wrong then too.
#[tokio::test]
async fn a_feed_that_refuses_is_named_but_of_no_use() {
    let (site, dead) = Site::with_page(page(&(names(DEAD) + &names("/new")))).await;
    site.serve("/new", ResponseTemplate::new(403)).await;
    assert!(site.names_no_use(dead).await);
    assert_eq!(site.asked().await, ["/", "/new"]);
}

/// It may belong to somebody else now, and only the user can tell.
#[tokio::test]
async fn a_followed_feed_that_waits_for_an_answer_is_not_offered() {
    let (site, dead) = Site::with_page(page(&names("/new"))).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let new = site.dead(&site.url("/new"));
    assert_eq!(site.found(dead).await.as_deref(), Some("/new"));
    site.t.stop_with(new, FeedError::OtherFeed);
    assert!(site.names_no_use(dead).await);
    // Nor taken, when it was offered before.
    let replaced = site.refresher.replace(dead, &site.url("/new")).await;
    assert!(replaced.is_err());
    assert_eq!(site.asked().await, ["/", "/new", "/"]);
}

#[tokio::test]
async fn a_followed_feed_that_stopped_has_to_answer_first() {
    let (site, dead) = Site::with_page(page("")).await;
    let link = site.url("/new");
    let new = site.dead(&link);
    let before = site.all();
    assert!(site.refresher.replace(dead, &link).await.is_err());
    assert_eq!((site.hits().await, site.all()), (1, before));
    site.serve("/new", feed(&item("One", 1))).await;
    let replaced = site.refresher.replace(dead, &link).await.unwrap();
    assert_eq!((replaced.new, replaced.was_there()), (new, true));
    assert_eq!((site.hits().await, site.followed()), (2, vec![new]));
    assert_eq!(site.t.info(new).stopped, None);
}

/// "No other feed was found" would be wrong then.
#[tokio::test]
async fn a_feed_that_only_fails_now_is_an_error() {
    let (site, dead) = Site::with_page(page(&names("/new"))).await;
    site.serve("/new", ResponseTemplate::new(503)).await;
    let error = site.refresher.find_on_site(dead).await.err().unwrap();
    assert!(matches!(
        error,
        PipelineError::Fetch(FetchError::Status(503))
    ));
}

#[tokio::test]
async fn a_replacement_comes_with_its_articles() {
    let (site, dead) = Site::with_page(page("")).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let replaced = site.refresher.replace(dead, &site.url("/new")).await;
    let replaced = replaced.unwrap();
    assert_eq!(site.followed(), [replaced.new]);
    let info = site.t.info(replaced.new);
    assert_eq!((&*info.title, info.last_error), ("Pier", None));
    let count = "SELECT count(*) FROM item";
    let count: i64 = site.t.sql().query_row(count, [], |row| row.get(0)).unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn a_replacement_that_fails_changes_nothing() {
    let (site, dead) = Site::with_page(page(&names("/new"))).await;
    site.serve("/r", leads_home()).await;
    site.serve("/500", ResponseTemplate::new(500)).await;
    let before = site.all();
    // The page names a feed, but it is not what the user saw.
    for link in ["/", "/r", "/404", "/500", DEAD] {
        let replaced = site.refresher.replace(dead, &site.url(link)).await;
        assert!(replaced.is_err(), "{link}");
        assert_eq!(site.all(), before, "{link}");
    }
}

/// The place is taken by then, and the next refresh brings the articles.
#[tokio::test]
async fn a_replacement_stays_when_its_articles_cannot_be_saved() {
    let (site, dead) = Site::with_page(page("")).await;
    site.serve("/new", feed(&item("One", 1))).await;
    let broken = "CREATE TRIGGER broken BEFORE INSERT ON item
        BEGIN SELECT RAISE(ABORT, 'broken'); END;";
    site.t.sql().execute_batch(broken).unwrap();
    let replaced = site.refresher.replace(dead, &site.url("/new")).await;
    let new = replaced.unwrap().new;
    assert_eq!(site.followed(), [new]);
    let state = site.t.store.fetch_state(new).unwrap();
    assert!(is_due(&state, Timestamp::now()));
}

#[tokio::test]
async fn a_feed_that_is_followed_takes_the_place_without_a_request() {
    let (site, dead) = Site::with_page(page("")).await;
    // Another spelling of the same address.
    let new = site.t.store.add_feed(&site.url("/new"), "New", None);
    let new = new.unwrap();
    let replaced = site.refresher.replace(dead, &site.url("/new/")).await;
    let replaced = replaced.unwrap();
    assert_eq!((replaced.new, replaced.was_there()), (new, true));
    assert_eq!((site.followed(), site.hits().await), (vec![new], 0));
}

#[tokio::test]
async fn a_host_that_wants_a_pause_is_not_asked_for_a_replacement() {
    let (site, dead) = Site::with_page(page("")).await;
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "600");
    site.serve("/new", busy).await;
    let before = site.all();
    for _ in 0..3 {
        let replaced = site.refresher.replace(dead, &site.url("/new")).await;
        assert!(replaced.is_err());
    }
    assert_eq!((site.hits().await, site.all()), (1, before));
}

#[tokio::test(flavor = "multi_thread")]
async fn of_many_clicks_on_replace_one_counts() {
    let (site, dead) = Site::with_page(page("")).await;
    let answer = feed(&item("One", 1)).set_delay(Duration::from_millis(50));
    site.serve("/new", answer).await;
    let site = Arc::new(site);
    let mut clicks = JoinSet::new();
    for _ in 0..8 {
        let site = site.clone();
        clicks.spawn(async move { site.refresher.replace(dead, &site.url("/new")).await });
    }
    let done: Vec<_> = clicks.join_all().await;
    let mut done = done.into_iter().filter_map(Result::ok);
    let replaced = done.next().unwrap();
    assert!(done.next().is_none());
    assert_eq!(site.followed(), [replaced.new]);
    site.t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(site.followed(), [dead]);
}

/// Both answer after the click, and the place is taken while the refresh still has them.
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_of_both_feeds_meanwhile_changes_neither() {
    for was_there in [false, true] {
        let (site, dead) = Site::with_page(page("")).await;
        let wait = Duration::from_millis(100);
        let answer = feed(&item("One", 1)).set_delay(wait);
        site.serve("/new", answer).await;
        let gone = ResponseTemplate::new(410).set_delay(wait * 2);
        site.serve("/old.xml", gone).await;
        let due = |state: FetchState| FetchState {
            next_at: None,
            ..state
        };
        let state = site.t.store.fetch_state(dead).unwrap();
        site.t.store.set_fetch_state(dead, &due(state)).unwrap();
        if was_there {
            let new = site.t.store.add_feed(&site.url("/new"), "New", None);
            new.unwrap();
        }
        let before = site.followed();
        let day = |_| "2026-12-28".parse().unwrap();
        let refresh = site.refresher.refresh(Which::Due, day, || {});
        let link = site.url("/new");
        let replace = async {
            tokio::time::sleep(wait / 2).await;
            site.refresher.replace(dead, &link).await
        };
        let (refreshed, replaced) = tokio::join!(refresh, replace);
        refreshed.unwrap();
        let replaced = replaced.unwrap();
        assert_eq!(replaced.was_there(), was_there);
        assert_eq!(site.followed(), [replaced.new]);
        assert_eq!(site.t.info(replaced.new).last_error, None);
        site.t.store.undo_replacement(&replaced).unwrap();
        assert_eq!(site.followed(), before);
        assert!(site.t.info(dead).stopped.is_some());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_comes_back_meanwhile_keeps_its_place() {
    let (site, dead) = Site::with_page(page("")).await;
    let slow = feed(&item("One", 1)).set_delay(Duration::from_millis(300));
    site.serve("/new", slow).await;
    site.serve("/old.xml", feed(&item("Two", 2))).await;
    let link = site.url("/new");
    let replace = site.refresher.replace(dead, &link);
    let (replaced, back) = tokio::join!(replace, site.refresher.retry(dead, true));
    back.unwrap();
    assert!(matches!(
        replaced,
        Err(PipelineError::Store(StoreError::NotFound))
    ));
    assert_eq!(site.followed(), [dead]);
}
