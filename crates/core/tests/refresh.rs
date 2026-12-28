//! A whole refresh: whose turn it is, how often each feed is asked, and which address it has.

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{TestStore, item, url};
use feedstone_core::pipeline::Pace;
use feedstone_core::settings::{Interval, Settings};
use feedstone_core::sources::{Resolution, Source};
use feedstone_core::store::{FeedError, FetchState, StoreError};
use jiff::{SignedDuration, Timestamp};
use rusqlite::params;
use tokio::time::{Instant, sleep, timeout};
use url::Url;
use uuid::Uuid;

fn minutes(count: i64) -> SignedDuration {
    SignedDuration::from_mins(count)
}

/// Minutes from now until the feed is due, rounded.
fn due_in(t: &TestStore, feed: Uuid) -> i64 {
    let next = t.store.fetch_state(feed).unwrap().next_at;
    let left = next
        .expect("the next fetch is planned")
        .duration_since(Timestamp::now());
    (left + SignedDuration::from_secs(30)).as_mins()
}

// Choosing how often

/// A feed that is due in this many minutes, and whose posts ask for a check every 45.
fn planned(t: &TestStore, name: &str, next: i64) -> Uuid {
    let feed = t.feed(name);
    let state = FetchState {
        next_at: Some(Timestamp::now() + minutes(next)),
        interval: Some(Duration::from_mins(45)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    feed
}

fn change(t: &TestStore, feed: Uuid, change: impl FnOnce(&mut FetchState)) {
    let mut state = t.store.fetch_state(feed).unwrap();
    change(&mut state);
    t.store.set_fetch_state(feed, &state).unwrap();
}

fn choose_for_all(t: &TestStore, interval: Interval) {
    let settings = Settings {
        interval,
        ..t.store.settings().unwrap()
    };
    t.store.save_settings(&settings).unwrap();
}

#[test]
fn a_shorter_choice_of_the_app_counts_from_now() {
    let t = TestStore::new();
    choose_for_all(&t, Interval::H24);
    let day = 24 * 60;
    let ordinary = planned(&t, "ordinary", day);
    let soon = planned(&t, "soon", 5);
    let own = planned(&t, "own", day);
    t.store.set_feed_interval(own, Some(Interval::H24)).unwrap();
    let paused = planned(&t, "paused", day);
    let failing = planned(&t, "failing", day);
    let was_paused = planned(&t, "was-paused", day);
    change(&t, paused, |state| {
        state.paused_until = Some(Timestamp::now() + minutes(day));
    });
    change(&t, was_paused, |state| {
        state.paused_until = Some(Timestamp::now() - minutes(1));
    });
    change(&t, failing, |state| {
        state.failures = 3;
        state.last_error = Some(FeedError::Server);
    });
    let never = t.feed("never");

    choose_for_all(&t, Interval::M15);
    assert_eq!(due_in(&t, ordinary), 15);
    assert_eq!(due_in(&t, was_paused), 15);
    assert_eq!(due_in(&t, soon), 5);
    for feed in [own, paused, failing] {
        assert_eq!(due_in(&t, feed), day);
    }
    // It was due already.
    assert_eq!(t.store.fetch_state(never).unwrap().next_at, None);

    // A longer one counts from the next check.
    choose_for_all(&t, Interval::H24);
    assert_eq!(due_in(&t, ordinary), 15);
}

#[test]
fn an_automatic_choice_is_worked_out_for_each_feed() {
    let t = TestStore::new();
    choose_for_all(&t, Interval::H24);
    let (one, other) = (planned(&t, "one", 600), planned(&t, "other", 600));
    change(&t, other, |state| state.interval = None);
    choose_for_all(&t, Interval::Automatic);
    assert_eq!((due_in(&t, one), due_in(&t, other)), (45, 30));
}

#[test]
fn a_shorter_choice_for_one_feed_counts_from_now() {
    let t = TestStore::new();
    let (feed, other) = (planned(&t, "one", 600), planned(&t, "other", 600));
    let choose = |interval| t.store.set_feed_interval(feed, interval).unwrap();
    choose(Some(Interval::H3));
    assert_eq!((due_in(&t, feed), due_in(&t, other)), (180, 600));
    choose(Some(Interval::H12));
    assert_eq!(due_in(&t, feed), 180);
    choose(None);
    assert_eq!(due_in(&t, feed), 45);

    change(&t, feed, |state| {
        state.next_at = Some(Timestamp::now() + minutes(300));
        state.failures = 1;
    });
    choose(Some(Interval::M15));
    assert_eq!(due_in(&t, feed), 300);
    let unknown = t.store.set_feed_interval(Uuid::now_v7(), None);
    assert!(matches!(unknown, Err(StoreError::NotFound)), "{unknown:?}");
}

/// Damage to the plan of one feed must not keep the user from choosing.
#[test]
fn a_damaged_plan_does_not_stop_a_choice() {
    let t = TestStore::new();
    let (damaged, other) = (planned(&t, "damaged", 600), planned(&t, "other", 600));
    t.sql()
        .execute(
            "UPDATE fetch_state SET next_at = 'x' WHERE feed_id = ?1",
            [damaged.as_bytes()],
        )
        .unwrap();
    choose_for_all(&t, Interval::M15);
    assert_eq!(due_in(&t, other), 15);
}

// Two addresses of one feed

fn add(t: &TestStore, link: &str) -> Uuid {
    t.store.add_feed(&url(link), "Title", None).unwrap()
}

fn address(t: &TestStore, feed: Uuid) -> String {
    t.store.feed(feed).unwrap().unwrap().url.into()
}

fn followed(t: &TestStore) -> Vec<Uuid> {
    let feeds = t.store.feeds().unwrap();
    feeds.into_iter().map(|feed| feed.id).collect()
}

fn settle(t: &TestStore, feed: Uuid, answered: &str) -> Uuid {
    t.store.settle_address(feed, &url(answered)).unwrap()
}

/// Makes a folder and puts feeds in it, or at the top level. Returns the folder.
fn folder(t: &TestStore, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    let sql = "INSERT INTO folder (id, name, position, updated_at, device_id)
        SELECT ?1, ?2, '5', '2026-01-01T00:00:00.000000000Z', id FROM device";
    t.sql().execute(sql, params![id.as_bytes(), name]).unwrap();
    id
}

fn place(t: &TestStore, folder: Option<Uuid>, feed: Uuid) {
    let sql = "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
        SELECT ?1, ?2, ?3, '5', '2026-01-01T00:00:00.000000000Z', id FROM device";
    let folder = folder.map(|id| id.as_bytes().to_vec());
    let id = Uuid::now_v7();
    t.sql()
        .execute(sql, params![id.as_bytes(), folder, feed.as_bytes()])
        .unwrap();
}

/// The folders in which a feed stands. The top level is `None`.
fn places(t: &TestStore, feed: Uuid) -> HashSet<Option<Uuid>> {
    let sql = "SELECT folder_id FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL";
    let conn = t.sql();
    let mut statement = conn.prepare(sql).unwrap();
    let rows = statement.query_map([feed.as_bytes()], |row| row.get::<_, Option<[u8; 16]>>(0));
    let folders = rows.unwrap().map(|id| id.unwrap().map(Uuid::from_bytes));
    folders.collect()
}

#[test]
fn a_feed_takes_the_address_that_its_site_prefers() {
    for (from, to) in [
        ("http://a.example/feed", "https://a.example/feed"),
        ("http://a.example/feed?x=1", "https://a.example/feed?x=1"),
        ("https://a.example/feed", "https://a.example/feed/"),
        ("https://a.example/feed/?x=1", "https://a.example/feed?x=1"),
        ("http://a.example/feed", "https://a.example/feed/"),
        ("http://a.example:81/feed", "http://a.example:81/feed/"),
    ] {
        let t = TestStore::new();
        let feed = add(&t, from);
        assert_eq!(settle(&t, feed, to), feed);
        assert_eq!(address(&t, feed), to);
        // Also when it answers from there again.
        assert_eq!(settle(&t, feed, to), feed);
        assert_eq!(followed(&t), [feed]);
    }
}

/// The address that answered never has the login, which the feed still needs.
#[test]
fn a_feed_keeps_its_login_in_the_new_address() {
    let t = TestStore::new();
    let feed = add(&t, "http://user:pw@a.example/feed");
    assert_eq!(settle(&t, feed, "https://a.example/feed"), feed);
    assert_eq!(address(&t, feed), "https://user:pw@a.example/feed");
}

#[test]
fn another_address_is_another_feed() {
    for (from, to) in [
        ("https://a.example/feed", "http://a.example/feed"),
        ("https://a.example/feed", "http://a.example/feed/"),
        ("http://a.example/feed", "https://b.example/feed"),
        ("http://a.example/feed", "https://www.a.example/feed"),
        ("http://a.example/feed", "https://a.example/rss"),
        ("http://a.example/feed", "https://a.example/feed//"),
        ("http://a.example/feed", "https://a.example/Feed"),
        ("http://a.example/feed", "https://a.example/feed?x=1"),
        ("http://a.example/feed?x=1", "https://a.example/feed?x=2"),
        ("http://a.example:8080/feed", "https://a.example/feed"),
        ("http://a.example/feed", "https://a.example:8443/feed"),
        ("http://a.example:81/feed", "https://a.example:81/feed"),
    ] {
        let t = TestStore::new();
        let feed = add(&t, from);
        let other = add(&t, to);
        assert_eq!(settle(&t, feed, to), feed, "{from} {to}");
        assert_eq!(address(&t, feed), from);
        assert_eq!(followed(&t), [feed, other]);
    }
}

#[test]
fn two_addresses_of_one_feed_become_one() {
    let t = TestStore::new();
    let old = add(&t, "http://a.example/feed");
    let new = add(&t, "https://a.example/feed");
    let (both, only_old) = (folder(&t, "Both"), folder(&t, "Old"));
    for (folder, feed) in [
        (Some(both), old),
        (Some(both), new),
        (Some(only_old), old),
        (None, new),
    ] {
        place(&t, folder, feed);
    }
    t.store.set_feed_important(old, true).unwrap();
    t.store.set_feed_name(old, Some("Mine")).unwrap();
    t.store.set_feed_interval(old, Some(Interval::H1)).unwrap();
    t.store.set_feed_interval(new, Some(Interval::H3)).unwrap();
    let article = t.created(item(old, "one"));
    t.store.set_saved(article, true).unwrap();

    assert_eq!(settle(&t, old, "https://a.example/feed"), new);
    assert_eq!(followed(&t), [new]);
    let info = t.info(new);
    assert_eq!((info.title.as_str(), info.important), ("Mine", true));
    assert_eq!(info.interval, Some(Interval::H3), "it keeps its choices");
    let expected = [Some(both), Some(only_old), None].into();
    assert_eq!(places(&t, new), expected);
    assert!(places(&t, old).is_empty());
    // What was saved stays.
    assert_eq!(t.store.saved(None).unwrap().items[0].id, article);
}

#[test]
fn the_feed_that_stays_keeps_its_name() {
    let t = TestStore::new();
    let old = add(&t, "https://a.example/feed/");
    let new = add(&t, "https://a.example/feed");
    t.store.set_feed_name(old, Some("Old")).unwrap();
    t.store.set_feed_name(new, Some("New")).unwrap();
    t.store.set_feed_important(new, true).unwrap();
    assert_eq!(settle(&t, old, "https://a.example/feed"), new);
    let info = t.info(new);
    assert_eq!((info.title.as_str(), info.important), ("New", true));
}

/// The user removed the other one, so nothing of it is worth keeping.
#[test]
fn a_removed_feed_takes_over_all_that_was_chosen() {
    let t = TestStore::new();
    let removed = add(&t, "https://a.example/feed");
    let old_place = folder(&t, "Before");
    place(&t, Some(old_place), removed);
    t.store.set_feed_name(removed, Some("Before")).unwrap();
    t.store.remove_feed(removed).unwrap();

    let feed = add(&t, "http://a.example/feed");
    let new_place = folder(&t, "Now");
    place(&t, Some(new_place), feed);
    t.store.set_feed_name(feed, Some("Now")).unwrap();
    t.store.set_feed_private(feed, true).unwrap();
    t.store.set_feed_full_page(feed, true).unwrap();
    t.store
        .set_feed_interval(feed, Some(Interval::H12))
        .unwrap();
    t.store.allow_host(feed, "a.example", 80).unwrap();
    let chosen = t.store.feed_options(feed).unwrap();

    assert_eq!(settle(&t, feed, "https://a.example/feed"), removed);
    assert_eq!(followed(&t), [removed]);
    assert_eq!(t.store.feed_options(removed).unwrap(), chosen);
    assert_eq!(t.info(removed).title, "Now");
    assert_eq!(places(&t, removed), [Some(new_place)].into());
}

#[test]
fn a_feed_that_was_removed_meanwhile_does_not_come_back() {
    let t = TestStore::new();
    let feed = add(&t, "http://a.example/feed");
    let other = add(&t, "https://a.example/feed");
    t.store.remove_feed(feed).unwrap();
    t.store.remove_feed(other).unwrap();
    assert_eq!(settle(&t, feed, "https://a.example/feed"), feed);
    assert!(followed(&t).is_empty());
    let unknown = t
        .store
        .settle_address(Uuid::now_v7(), &url("https://a.example/"));
    assert!(matches!(unknown, Err(StoreError::NotFound)), "{unknown:?}");
}

// Turns

/// A source of the test. It reads the feeds on these ports of this computer.
struct Test {
    id: &'static str,
    gap: Duration,
    ports: Vec<u16>,
}

impl Test {
    fn with_gap(ms: u64) -> Test {
        Test {
            id: "test",
            gap: Duration::from_millis(ms),
            ports: vec![],
        }
    }
}

impl Source for Test {
    fn id(&self) -> &'static str {
        self.id
    }
    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }
    fn reads(&self, feed: &Url) -> bool {
        feed.port().is_some_and(|port| self.ports.contains(&port))
    }
    fn gap(&self) -> Duration {
        self.gap
    }
}

/// Whether nothing happens for a while.
async fn waits<T>(future: impl Future<Output = T>) -> bool {
    timeout(Duration::from_millis(50), future).await.is_err()
}

#[tokio::test]
async fn two_requests_run_at_a_time_for_each_host() {
    let pace = Pace::new();
    let a = url("https://a.example/1");
    let first = pace.turn(&a, None).await;
    let _second = pace.turn(&url("https://A.example/2"), None).await;
    assert!(waits(pace.turn(&a, None)).await);
    // The port counts, so these are other hosts.
    for other in [
        "https://a.example:444/",
        "http://a.example/",
        "https://b.example/",
    ] {
        assert!(!waits(pace.turn(&url(other), None)).await, "{other}");
    }
    // Those that gave up waiting take no place.
    drop(first);
    assert!(!waits(pace.turn(&a, None)).await);
}

#[tokio::test]
async fn a_page_goes_before_the_feeds_that_wait() {
    let pace = Pace::new();
    let link = url("https://a.example/");
    let source = Test::with_gap(0);
    let order = Mutex::new(Vec::new());
    let held = (pace.turn(&link, None).await, pace.turn(&link, None).await);
    let wait = async |name: &'static str, ms: u64, source: Option<&dyn Source>| {
        sleep(Duration::from_millis(ms)).await;
        let _turn = pace.turn(&link, source).await;
        order.lock().unwrap().push(name);
        sleep(Duration::from_millis(20)).await;
    };
    let free = async {
        sleep(Duration::from_millis(60)).await;
        let (first, second) = held;
        drop(first);
        // Only one place at a time, so that the order shows.
        sleep(Duration::from_millis(100)).await;
        drop(second);
    };
    tokio::join!(
        wait("feed 1", 0, Some(&source)),
        wait("feed 2", 10, Some(&source)),
        wait("page", 20, None),
        free,
    );
    assert_eq!(*order.lock().unwrap(), ["page", "feed 1", "feed 2"]);
}

#[tokio::test]
async fn a_source_with_a_gap_is_asked_once_at_a_time() {
    let pace = Arc::new(Pace::new());
    let gap = Duration::from_millis(100);
    let source = Test::with_gap(100);
    let spans = Mutex::new(Vec::new());
    let ask = async |host: &str| {
        let _turn = pace.turn(&url(host), Some(&source)).await;
        let start = Instant::now();
        sleep(Duration::from_millis(30)).await;
        spans.lock().unwrap().push((start, Instant::now()));
    };
    let start = Instant::now();
    tokio::join!(
        ask("https://a.example/"),
        ask("https://b.example/"),
        ask("https://c.example/"),
        async {
            // A page and another source do not wait for it.
            let other = Test {
                id: "other",
                ..Test::with_gap(100)
            };
            let _page = pace.turn(&url("https://a.example/"), None).await;
            let _other = pace.turn(&url("https://d.example/"), Some(&other)).await;
            assert!(start.elapsed() < Duration::from_millis(50));
        }
    );
    let spans = spans.into_inner().unwrap();
    assert_eq!(spans.len(), 3);
    for pair in spans.windows(2) {
        assert!(pair[1].0.duration_since(pair[0].1) >= gap);
    }
}

/// A feed that waits for its source must not keep others from the host.
#[tokio::test]
async fn waiting_for_a_source_holds_no_host() {
    let pace = Pace::new();
    let link = url("https://a.example/");
    let slow = Test::with_gap(10_000);
    drop(pace.turn(&link, Some(&slow)).await);
    let other = Test {
        id: "other",
        ..Test::with_gap(0)
    };
    tokio::select! {
        biased;
        _ = pace.turn(&link, Some(&slow)) => panic!("the gap was not kept"),
        () = async {
            for _ in 0..3 {
                assert!(!waits(pace.turn(&link, Some(&other))).await);
            }
        } => {}
    }
}
