//! The contracts of phase 1c: version 2 of the source contract, migration 008, and what the store
//! keeps for each feed.

mod common;

use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use common::{TestStore, item, url};
use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::metadata::Origin;
use feedstone_core::fetch::{Fetcher, Response};
use feedstone_core::home::Page;
use feedstone_core::pipeline::{Pace, Refresher, Which, load_full, needs_page, subscribe};
use feedstone_core::search::Query;
use feedstone_core::settings::{Interval, ReadingLanguage, Settings, in_use};
use feedstone_core::sources::{
    CONTRACT_VERSION, ParsedFeed, Resolution, Source, SourceError, Sources, looks_private,
};
use feedstone_core::store::{
    Added, ArticleSource, FeedOptions, FetchState, ListId, NewFeed, NewItem, Node, Outline, Saved,
    Store, StoreError,
};
use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, params};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

impl TestStore {
    fn options(&self, feed: Uuid) -> FeedOptions {
        self.store.feed_options(feed).unwrap()
    }

    /// The feeds with a live place at the top level, in their order.
    fn places(&self) -> Vec<Uuid> {
        let sql = self.sql();
        let mut statement = sql
            .prepare(
                "SELECT feed_id FROM folder_feed WHERE folder_id IS NULL AND deleted_at IS NULL
                 ORDER BY position",
            )
            .unwrap();
        let feeds = statement.query_map([], |row| row.get::<_, [u8; 16]>(0));
        feeds
            .unwrap()
            .map(|id| Uuid::from_bytes(id.unwrap()))
            .collect()
    }

    /// Adds a place by SQL, as another device could. Gives its ID.
    fn add_place(&self, folder: Option<Uuid>, feed: Uuid, deleted: bool) -> rusqlite::Result<Uuid> {
        let id = Uuid::now_v7();
        let folder = folder.map(Uuid::into_bytes);
        self.sql().execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id, deleted_at)
             VALUES (?1, ?2, ?3, 'V', '', x'01', iif(?4, 'x', NULL))",
            params![id.as_bytes(), folder, feed.as_bytes(), deleted],
        )?;
        Ok(id)
    }

    fn added_at(&self, feed: Uuid) -> Option<Timestamp> {
        let sql = "SELECT added_at FROM subscription WHERE feed_id = ?1";
        let at: Option<String> = self
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0))
            .unwrap();
        at.map(|at| at.parse().unwrap())
    }
}

// Migration 008

const VERSION_7: [&str; 7] = [
    include_str!("../src/store/sql/001_initial.sql"),
    include_str!("../src/store/sql/002_home.sql"),
    include_str!("../src/store/sql/003_images.sql"),
    include_str!("../src/store/sql/004_fetch_limits.sql"),
    include_str!("../src/store/sql/005_page_entry.sql"),
    include_str!("../src/store/sql/006_pauses.sql"),
    include_str!("../src/store/sql/007_missing_pictures.sql"),
];

/// Opens a database of version 7 that has the same data as `t`, in a folder inside its folder.
fn from_version_7(t: &TestStore) -> TestStore {
    let folder = t.folder.join("old");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("test.db");
    let old = Connection::open(&path).unwrap();
    for migration in VERSION_7 {
        old.execute_batch(migration).unwrap();
    }
    let new = t.folder.join("test.db");
    old.execute("ATTACH DATABASE ?1 AS new", [new.to_str().unwrap()])
        .unwrap();
    old.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA user_version = 7;")
        .unwrap();
    let texts = |sql: &str| -> Vec<String> {
        let mut statement = old.prepare(sql).unwrap();
        let texts = statement.query_map([], |row| row.get(0)).unwrap();
        texts.map(Result::unwrap).collect()
    };
    for table in texts("SELECT name FROM main.sqlite_schema WHERE type = 'table'") {
        let columns = texts(&format!("SELECT name FROM pragma_table_info('{table}')")).join(", ");
        let copy =
            format!("INSERT INTO main.{table} ({columns}) SELECT {columns} FROM new.{table}");
        old.execute(&copy, []).unwrap();
    }
    drop(old);
    let store = Store::open(&path).unwrap();
    TestStore { folder, store }
}

#[test]
fn a_version_7_database_keeps_everything() {
    let t = TestStore::new();
    let feeds = ["Zeta", "alpha", "Beta"].map(|name| {
        let link = url(&format!("https://{name}.example/feed"));
        t.store.add_feed(&link, name, None).unwrap()
    });
    t.store.set_feed_important(feeds[0], true).unwrap();
    let articles: Vec<_> = (0..30)
        .map(|n| t.created(item(feeds[n % 3], &format!("a{n}"))))
        .collect();
    t.store.mark_read(articles[0]).unwrap();
    t.store.set_done(articles[3], true).unwrap();
    t.store.set_saved(articles[2], true).unwrap();
    let state = FetchState {
        etag: Some("e".into()),
        next_at: Some(Timestamp::now()),
        failures: 2,
        ..FetchState::default()
    };
    t.store.set_fetch_state(feeds[1], &state).unwrap();
    t.store.remove_feed(feeds[2]).unwrap();
    let (now, day) = (Timestamp::now(), date(2026, 12, 27));
    t.store.home(now, day, None).unwrap();

    let all = |store: &Store| {
        let contents: Vec<_> = articles.iter().map(|id| store.article(*id)).collect();
        (
            store.feed_infos().unwrap(),
            store.latest(100).unwrap(),
            store.home(now, day, None).unwrap(),
            store.saved(None).unwrap(),
            contents.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            feeds.map(|feed| store.fetch_state(feed).unwrap()),
            store.settings().unwrap(),
        )
    };
    let before = all(&t.store);
    assert_eq!(before.2.priority.len(), 9);
    let moved = from_version_7(&t);
    assert_eq!(all(&moved.store), before);

    // Each feed has one place, by name, the removed one too.
    assert_eq!(moved.places(), [feeds[1], feeds[2], feeds[0]]);
    assert_eq!(moved.added_at(feeds[0]), None);
    moved.store.restore_feed(feeds[2]).unwrap();
    let shown: Vec<_> = moved.store.tree().unwrap().iter().map(feed_of).collect();
    assert_eq!(shown, [feeds[1], feeds[2], feeds[0]]);
}

fn feed_of(node: &Node) -> Uuid {
    match node {
        Node::Feed { feed_id, .. } => *feed_id,
        Node::Folder { name, .. } => panic!("no folder was made: {name}"),
    }
}

#[test]
fn a_feed_stands_once_in_each_folder() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let folder = Uuid::now_v7();
    t.sql()
        .execute(
            "INSERT INTO folder (id, name, position, updated_at, device_id)
             VALUES (?1, 'F', 'V', '', x'01')",
            [folder.as_bytes()],
        )
        .unwrap();
    for place in [None, Some(folder)] {
        // Deleted ones do not count.
        t.add_place(place, feed, true).unwrap();
        t.add_place(place, feed, true).unwrap();
        let live = t.add_place(place, feed, false).unwrap();
        assert!(t.add_place(place, feed, false).is_err());
        // Nor does it keep one from coming back.
        let delete = "UPDATE folder_feed SET deleted_at = 'x' WHERE id = ?1";
        t.sql().execute(delete, [live.as_bytes()]).unwrap();
        t.add_place(place, feed, false).unwrap();
    }
    // One place moves onto another that was deleted.
    t.change("UPDATE folder_feed SET deleted_at = 'x' WHERE folder_id IS NULL");
    t.change("UPDATE folder_feed SET folder_id = NULL WHERE deleted_at IS NULL");
    assert_eq!(t.places(), [feed]);
}

// What is kept for each feed

#[test]
fn the_fetch_state_keeps_the_interval() {
    let t = TestStore::new();
    let feed = t.feed("a");
    assert_eq!(t.store.fetch_state(feed).unwrap().interval, None);
    let state = FetchState {
        interval: Some(Duration::from_secs(1234)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    assert_eq!(t.store.fetch_state(feed).unwrap(), state);
    // One that is damaged is measured again.
    t.change("UPDATE fetch_state SET interval_s = -5");
    assert_eq!(t.store.fetch_state(feed).unwrap().interval, None);
}

#[test]
fn the_moment_a_feed_was_added_is_kept() {
    let t = TestStore::new();
    let start = Timestamp::now();
    let feed = t.feed("a");
    let first = t.added_at(feed).unwrap();
    assert!((start..=Timestamp::now()).contains(&first));
    // It is there already.
    t.feed("a");
    t.store.remove_feed(feed).unwrap();
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.added_at(feed), Some(first));
    t.store.remove_feed(feed).unwrap();
    t.feed("a");
    assert!(t.added_at(feed).unwrap() > first);
}

#[test]
fn a_feed_takes_its_title_and_site_once() {
    let t = TestStore::new();
    let link = url("https://a.example/feed");
    let feed = t.store.add_feed(&link, "", None).unwrap();
    t.store.set_feed_name(feed, Some("Mine")).unwrap();
    let site = url("https://site.example/");
    let shown = || (t.info(feed).own_title, t.info(feed).site);
    t.store.fill_feed(feed, "First", Some(&site)).unwrap();
    assert_eq!(shown(), ("First".into(), Some(site.clone())));
    let other = url("https://other.example/");
    t.store.fill_feed(feed, "Second", Some(&other)).unwrap();
    assert_eq!(shown(), ("First".into(), Some(site)));
    assert_eq!(t.info(feed).title, "Mine");
    // One that was removed in the meantime stays removed.
    t.store.remove_feed(feed).unwrap();
    t.store.fill_feed(feed, "Third", None).unwrap();
    assert!(t.store.feeds().unwrap().is_empty());
}

fn chosen() -> FeedOptions {
    FeedOptions {
        private: true,
        full_page: true,
        no_pages: false,
        allowed_host: Some(("nas.example".into(), 8080)),
        interval: Some(Interval::H3),
    }
}

fn choose(t: &TestStore, feed: Uuid) {
    let options = chosen();
    let (host, port) = options.allowed_host.unwrap();
    t.store.allow_host(feed, "old.example", 1).unwrap();
    t.store.allow_host(feed, &host, port).unwrap();
    t.store.set_feed_private(feed, options.private).unwrap();
    t.store.set_feed_full_page(feed, options.full_page).unwrap();
    t.store.set_feed_interval(feed, options.interval).unwrap();
    t.store.set_feed_name(feed, Some("Mine")).unwrap();
}

#[test]
fn a_restored_feed_has_its_choices_and_one_added_again_starts_anew() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let place = t.add_place(None, feed, false).unwrap();
    choose(&t, feed);
    assert_eq!(t.options(feed), chosen());
    let before = t.info(feed);
    assert_eq!((&*before.title, before.named), ("Mine", true));

    t.store.remove_feed(feed).unwrap();
    t.store.restore_feed(feed).unwrap();
    assert_eq!((t.options(feed), t.info(feed)), (chosen(), before.clone()));
    // Adding one that is there changes no choice.
    t.feed("a");
    assert_eq!((t.options(feed), t.info(feed)), (chosen(), before));
    let is_shown = |id| t.store.tree().unwrap() == [Node::Feed { id, feed_id: feed }];
    assert!(is_shown(place));

    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.store.tree().unwrap(), []);
    t.feed("a");
    let nothing = FeedOptions {
        private: false,
        full_page: false,
        no_pages: false,
        allowed_host: None,
        interval: None,
    };
    assert_eq!(t.options(feed), nothing);
    let info = t.info(feed);
    assert_eq!((&*info.title, info.named), ("a", false));
    // Its old places are gone. Without one, it is shown with its own ID.
    assert!(t.places().is_empty());
    assert!(is_shown(feed));
}

#[test]
fn choices_need_a_feed() {
    let t = TestStore::new();
    let removed = t.feed("a");
    t.store.remove_feed(removed).unwrap();
    for id in [removed, Uuid::now_v7()] {
        for result in [
            t.store.set_feed_private(id, true),
            t.store.set_feed_full_page(id, true),
            t.store.set_feed_interval(id, None),
            t.store.set_feed_name(id, None),
        ] {
            assert!(matches!(result, Err(StoreError::NotFound)));
        }
    }
    let id = Uuid::now_v7();
    assert!(matches!(
        t.store.allow_host(id, "a.example", 80),
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        t.store.set_no_pages(id, true),
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        t.store.feed_options(id),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn a_feed_is_called_by_its_name_then_its_title_then_its_host() {
    let t = TestStore::new();
    let link = url("https://u:secret@a.example/feed?token=secret");
    let feed = t.store.add_feed(&link, "", None).unwrap();
    let name = || {
        let info = t.info(feed);
        (info.title, info.own_title, info.named)
    };
    let host = || "a.example".to_string();
    assert_eq!(name(), (host(), host(), false));
    t.store.add_feed(&link, "Title", None).unwrap();
    assert_eq!(name(), ("Title".into(), "Title".into(), false));
    t.store.set_feed_name(feed, Some("  Mine ")).unwrap();
    assert_eq!(name(), ("Mine".into(), "Title".into(), true));
    let long = "é".repeat(600);
    t.store.set_feed_name(feed, Some(&long)).unwrap();
    assert_eq!(name().0.chars().count(), 500);
    t.store.set_feed_name(feed, Some(" ")).unwrap();
    assert_eq!(name(), ("Title".into(), "Title".into(), false));
}

#[test]
fn an_address_decides_whether_a_feed_is_private_until_the_user_does() {
    let t = TestStore::new();
    let link = url("https://a.example/feed?token=x");
    let secret = t.store.add_feed(&link, "A", None).unwrap();
    let open = t.feed("b");
    let private = |feed| (t.options(feed).private, t.info(feed).private);
    assert_eq!(
        (private(secret), private(open)),
        ((true, true), (false, false))
    );
    t.store.set_feed_private(secret, false).unwrap();
    t.store.set_feed_private(open, true).unwrap();
    assert_eq!(
        (private(secret), private(open)),
        ((false, false), (true, true))
    );
}

#[test]
fn a_feed_tells_how_often_it_is_checked() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let minutes = || t.info(feed).checked_every.as_secs() / 60;
    assert_eq!(minutes(), 30);
    let paused_until = Some("2026-12-27T12:00:00Z".parse().unwrap());
    let state = FetchState {
        interval: Some(Duration::from_secs(45 * 60)),
        paused_until,
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    assert_eq!((minutes(), t.info(feed).paused_until), (45, paused_until));
    let settings = Settings {
        interval: Interval::H12,
        ..Settings::default()
    };
    t.store.save_settings(&settings).unwrap();
    assert_eq!(minutes(), 12 * 60);
    t.store
        .set_feed_interval(feed, Some(Interval::Automatic))
        .unwrap();
    assert_eq!(minutes(), 45);
    // From a newer version of the app.
    t.change("UPDATE subscription SET check_interval = 'H99'");
    assert_eq!((minutes(), t.info(feed).interval), (12 * 60, None));
    assert_eq!(t.options(feed).interval, None);
}

#[test]
fn the_choice_of_a_feed_wins_over_that_of_the_app() {
    let hours = |n: u64| Duration::from_secs(n * 3600);
    let minutes = |n: u64| Duration::from_secs(n * 60);
    use Interval::*;
    for (feed, app, measured, expected) in [
        (None, Automatic, None, minutes(30)),
        (None, Automatic, Some(hours(2)), hours(2)),
        (None, Automatic, Some(minutes(1)), minutes(15)),
        (None, Automatic, Some(hours(99)), hours(24)),
        (None, H24, Some(hours(2)), hours(24)),
        (Some(Automatic), H24, Some(hours(2)), hours(2)),
        (Some(H1), H24, Some(hours(2)), hours(1)),
        (Some(M15), Automatic, None, minutes(15)),
        (Some(M30), Automatic, None, minutes(30)),
        (Some(H3), Automatic, None, hours(3)),
        (Some(H12), Automatic, None, hours(12)),
    ] {
        assert_eq!(in_use(feed, app, measured), expected, "{feed:?} {app:?}");
    }
}

#[test]
fn settings_from_before_have_the_new_defaults() {
    let t = TestStore::new();
    assert_eq!(t.store.settings().unwrap().interval, Interval::Automatic);
    let settings = Settings {
        interval: Interval::H1,
        reading: vec![
            ReadingLanguage::Pt,
            ReadingLanguage::En,
            ReadingLanguage::Pt,
        ],
        ..Settings::default()
    };
    let saved = t.store.save_settings(&settings).unwrap();
    assert_eq!(saved.reading, [ReadingLanguage::En, ReadingLanguage::Pt]);
    assert_eq!(t.store.settings().unwrap(), saved);

    t.change(r#"UPDATE setting SET value = '{"theme":"dark"}'"#);
    let old = t.store.settings().unwrap();
    assert_eq!((old.interval, old.reading), (Interval::Automatic, vec![]));
    t.change(r#"UPDATE setting SET value = '{"interval":"H99","reading":["xx","es",3]}'"#);
    let newer = t.store.settings().unwrap();
    let expected = (Interval::Automatic, vec![ReadingLanguage::Es]);
    assert_eq!((newer.interval, newer.reading), expected);
}

#[test]
fn new_points_are_stored_without_a_change_of_the_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let talk = url("https://talk.example/1");
    let with = |points, discussion: Option<&Url>| {
        let mut item = item(feed, "one");
        item.points = points;
        item.discussion = discussion.cloned();
        t.store.save_item(item).unwrap()
    };
    let Saved::Created(id) = with(Some(1), Some(&talk)) else {
        panic!("it is new");
    };
    let sources = || t.store.article(id).unwrap().unwrap().sources;
    let expected = |points, discussion: Option<&Url>| {
        [ArticleSource {
            feed_id: feed,
            title: "a".into(),
            discussion: discussion.cloned(),
            points,
        }]
    };
    assert_eq!(sources(), expected(Some(1), Some(&talk)));
    assert_eq!(with(Some(123), Some(&talk)), Saved::Unchanged(id));
    assert_eq!(sources(), expected(Some(123), Some(&talk)));
    // Not known this time, which says nothing about the last one.
    assert_eq!(with(None, Some(&talk)), Saved::Unchanged(id));
    assert_eq!(sources(), expected(Some(123), Some(&talk)));
    assert_eq!(with(None, None), Saved::Unchanged(id));
    assert_eq!(sources(), expected(Some(123), None));
    // Under the name that the user gave.
    t.store.set_feed_name(feed, Some("Mine")).unwrap();
    assert_eq!(sources()[0].title, "Mine");
    // A damaged one does not hide the article.
    t.change("UPDATE item SET discussion = 'x', points = -1");
    assert_eq!(
        (&sources()[0].discussion, sources()[0].points),
        (&None, None)
    );
    // Nor does a damaged address of its feed.
    t.store.set_feed_name(feed, None).unwrap();
    t.change("UPDATE feed SET url = 'x'");
    assert_eq!(sources()[0].title, "a");
}

#[test]
fn an_article_and_its_card_tell_about_its_feed() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "one"));
    assert_eq!(t.store.latest(1).unwrap()[0].feeds, [feed]);
    let flags = || {
        let article = t.store.article(id).unwrap().unwrap();
        (article.no_pages, article.full_page, article.page_unused)
    };
    assert_eq!(flags(), (false, false, false));
    t.store.set_no_pages(feed, true).unwrap();
    t.store.set_feed_full_page(feed, true).unwrap();
    assert_eq!(flags(), (true, true, false));
    assert!(t.info(feed).no_pages && t.options(feed).no_pages);
}

#[test]
fn unread_articles_are_counted_for_each_feed() {
    let t = TestStore::new();
    let (a, b, removed) = (t.feed("a"), t.feed("b"), t.feed("c"));
    let save = |feed, key: &str| t.created(item(feed, key));
    let articles = ["1", "2", "3", "4"].map(|key| save(a, key));
    save(removed, "5");
    t.store.mark_read(articles[0]).unwrap();
    t.store.set_done(articles[1], true).unwrap();
    t.store.set_saved(articles[2], true).unwrap();
    t.store.remove_feed(removed).unwrap();
    // The last one was old when it arrived.
    t.sql()
        .execute(
            "INSERT INTO item_state (id, article_id, is_old, updated_at, device_id)
             VALUES (?1, ?1, 1, '', x'01')",
            [articles[3].as_bytes()],
        )
        .unwrap();
    let unread = t.store.unread().unwrap();
    assert_eq!(unread.feeds, [(a, 1), (b, 0)].into());
}

// What later tasks fill. Whoever fills it removes the test of their task.

#[test]
fn until_task_4_an_address_stays() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let other = url("https://a.example/feed/");
    assert_eq!(t.store.settle_address(feed, &other).unwrap(), feed);
}

#[test]
fn until_task_5_no_articles_are_merged() {
    let t = TestStore::new();
    for name in ["a", "b"] {
        t.created(item(t.feed(name), "one"));
    }
    assert!(!t.store.catch_up(200).unwrap());
    assert_eq!(t.store.latest(10).unwrap().len(), 2);
}

#[test]
fn until_task_6_the_choice_of_full_pages_changes_nothing() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "one"));
    t.store.set_feed_full_page(feed, true).unwrap();
    assert!(!needs_page(&t.store.article(id).unwrap().unwrap()));
}

#[test]
fn until_task_7_a_search_finds_nothing() {
    let t = TestStore::new();
    t.created(item(t.feed("a"), "one"));
    let query = Query::parse("one").unwrap();
    assert_eq!(t.store.search(&query, None).unwrap(), Page::default());
}

#[test]
fn until_task_9_there_are_no_folders_and_lists() {
    let t = TestStore::new();
    let (first, second) = (t.feed("b"), t.feed("a"));
    t.created(item(first, "one"));
    let node = |feed_id| Node::Feed {
        id: feed_id,
        feed_id,
    };
    assert_eq!(t.store.tree().unwrap(), [node(first), node(second)]);
    let not_found = |result: Result<(), StoreError>| {
        assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
    };
    not_found(t.store.add_outlines(&[]).map(|_: Added| ()));
    not_found(t.store.create_folder(None, "F").map(|_| ()));
    not_found(t.store.rename_folder(first, "F"));
    not_found(t.store.move_node(first, None, None));
    not_found(t.store.remove_place(first));
    not_found(t.store.remove_folder(first).map(|_| ()));
    assert_eq!(t.store.export(true).unwrap(), (vec![], 0));
    let list = ListId::Feed(first);
    assert_eq!(t.store.articles_in(list, None).unwrap(), Page::default());
    let (at, count) = t.store.done_all(list).unwrap();
    assert_eq!(count, 0);
    t.store.undo_done_all(at).unwrap();
    let unread = t.store.unread().unwrap();
    assert_eq!((unread.folders.len(), unread.unchecked), (0, 0));
}

#[test]
fn an_outline_never_prints_an_address() {
    let feed = Outline::Feed(NewFeed {
        url: url("https://c.example/feed?token=secret"),
        name: None,
        site: Some(url("https://c.example/secret")),
    });
    let outline = Outline::Folder {
        name: "F".into(),
        children: vec![feed],
    };
    assert!(!format!("{outline:?}").contains("secret"));
}

#[test]
fn nothing_is_no_query() {
    assert!(Query::parse(" \n").is_none());
}

#[test]
fn an_article_opens_without_its_subscription() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "one"));
    t.store.set_feed_full_page(feed, true).unwrap();
    // Only damage or a sync can take it away.
    t.change("DELETE FROM subscription");
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(article.sources[0].title, "a");
    assert!(!article.full_page);
}

// Sources

struct Test;

impl Source for Test {
    fn id(&self) -> &'static str {
        "test"
    }
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let is_known = link.host_str() == Some("test.example");
        is_known.then(|| Resolution::Feed(url("https://feeds.test.example/1")))
    }
    fn reads(&self, feed: &Url) -> bool {
        feed.host_str() == Some("feeds.test.example")
    }
}

fn response(body: &str) -> Response {
    Response {
        final_url: url("https://feeds.test.example/1"),
        status: 200,
        content_type: None,
        body: body.to_string(),
        etag: None,
        last_modified: None,
        retry_after: None,
    }
}

fn rss(inside: &str) -> String {
    format!(r#"<rss version="2.0"><channel><title>T</title>{inside}</channel></rss>"#)
}

#[test]
fn the_first_source_that_knows_an_address_gets_it() {
    assert_eq!(CONTRACT_VERSION, 2);
    let built_in = Sources::built_in();
    let feed = url("https://site.example/feed");
    assert_eq!(built_in.of(&feed).id(), "feed");
    let (source, resolution) = built_in.resolve(&feed).unwrap();
    assert_eq!(source.id(), "feed");
    // An ordinary link stays as it is.
    assert!(matches!(resolution, Resolution::Feed(link) if link == feed));
    for link in [
        "file:///etc/passwd",
        "mailto:a@site.example",
        "javascript:alert(1)",
    ] {
        assert!(built_in.resolve(&url(link)).is_none(), "{link}");
    }

    let sources = Sources::new(vec![Box::new(Test)]);
    let (source, resolution) = sources.resolve(&url("https://test.example/x")).unwrap();
    assert_eq!(source.id(), "test");
    let Resolution::Feed(link) = resolution else {
        panic!("nothing has to be asked");
    };
    assert_eq!(sources.of(&link).id(), "test");
    assert_eq!(sources.of(&feed).id(), "feed");
}

#[test]
fn a_source_without_rules_of_its_own_reads_a_feed() {
    let source: &dyn Source = &Test;
    let feed = url("https://feeds.test.example/1");
    let request = source.plan(&feed);
    assert_eq!((request.url, request.max_bytes), (feed.clone(), 10_000_000));
    let answer = response(&rss("<item><title>One</title></item>"));
    let mut parsed: ParsedFeed = source.parse(&answer).unwrap();
    assert_eq!(parsed.items.len(), 1);
    assert_eq!((parsed.items[0].points, parsed.no_pages), (None, false));
    assert!(source.more(&parsed).is_empty());
    let before = parsed.clone();
    source.parse_more(&mut parsed, &[]);
    assert_eq!(parsed, before);
    assert_eq!(source.gap(), Duration::ZERO);
    assert_eq!(
        source.read_answer(&feed, &answer),
        Err(SourceError::NotAFeed)
    );
}

#[test]
fn the_link_to_the_comments_is_the_discussion() {
    let source: &dyn Source = &Test;
    let of = |inside: &str| {
        let body = rss(&format!("<item><title>One</title>{inside}</item>"));
        source.parse(&response(&body)).unwrap().items.remove(0)
    };
    let item = of("<link>https://a.example/1</link><comments>https://talk.example/1</comments>");
    assert_eq!(item.discussion, Some(url("https://talk.example/1")));
    assert_eq!(item.link, Some(url("https://a.example/1")));
    assert_eq!(of("<link>https://a.example/1</link>").discussion, None);
    for hostile in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
    ] {
        let item = of(&format!("<comments>{hostile}</comments>"));
        assert_eq!(item.discussion, None, "{hostile}");
    }
    let long = format!(
        "<comments>https://a.example/{}</comments>",
        "x".repeat(3000)
    );
    assert_eq!(of(&long).discussion, None);
    // `feed-rs` drops it when it is the link itself. A source that needs it reads `link` then.
    let same = "https://talk.example/1";
    let item = of(&format!("<link>{same}</link><comments>{same}</comments>"));
    assert_eq!((item.link, item.discussion), (Some(url(same)), None));
}

/// The UI gets the discussion, and the address of a feed may be a secret.
#[test]
fn a_discussion_never_has_the_login_or_the_address_of_the_feed() {
    let source: &dyn Source = &Test;
    let feed = url("https://user:pw@a.example/feed?token=secret");
    let of = |comments: &str| {
        let body = rss(&format!(
            "<item><title>One</title><comments>{comments}</comments></item>"
        ));
        let mut answer = response(&body);
        answer.final_url = feed.clone();
        source.parse(&answer).unwrap().items.remove(0).discussion
    };
    assert_eq!(of("/post/1"), Some(url("https://a.example/post/1")));
    assert_eq!(
        of("https://x:y@b.example/1"),
        Some(url("https://b.example/1"))
    );
    for own in ["#c", "?token=secret", "/feed?token=secret#c", feed.as_str()] {
        assert_eq!(of(own), None, "{own}");
    }
}

/// The user's login is only for the feed. One that the feed writes itself goes too.
#[test]
fn no_link_of_a_feed_has_a_login() {
    let source: &dyn Source = &Test;
    let items = "<link>/</link>\
        <item><title>One</title><guid>1</guid><link>/1</link><comments>/talk</comments>\
        <enclosure url='/one.jpg' type='image/jpeg' length='1'/>\
        <description>&lt;p>&lt;a href='/a'>A&lt;/a> &lt;a href='https://x:pw@b.example/'>B&lt;/a>\
        &lt;a href='mailto:ana@a.example'>C&lt;/a>&lt;/p>&lt;img src='/two.jpg'></description></item>\
        <item><title>Two</title><guid isPermaLink='true'>https://x:pw@a.example/2</guid></item>";
    let plain = "https://a.example/feed";
    let with_login = "https://user:pw@a.example/feed";
    for (address, base) in [
        (with_login, ""),
        (plain, "xml:base='https://user:pw@a.example/'"),
        (with_login, "xml:base='/'"),
    ] {
        let body = rss(items).replace("<rss", &format!("<rss {base}"));
        let mut answer = response(&body);
        answer.final_url = url(address);
        let mut parsed = source.parse(&answer).unwrap();
        // The ID as the feed gives it, which nobody sees. Another one would be a new entry.
        assert_eq!(parsed.items[1].key, "https://x:pw@a.example/2");
        parsed.items[1].key.clear();
        let shown = format!("{parsed:?}");
        assert!(!shown.contains("pw"), "{address} {base}: {shown}");
        let [one, two] = &parsed.items[..] else {
            panic!("there are two");
        };
        assert_eq!(parsed.site, Some(url("https://a.example/")));
        assert_eq!(one.link, Some(url("https://a.example/1")));
        assert_eq!(two.link, Some(url("https://a.example/2")));
        assert_eq!(one.discussion, Some(url("https://a.example/talk")));
        let image = one.metadata.image.as_ref().unwrap();
        assert_eq!(image.value, url("https://a.example/one.jpg"));
        for kept in ["/a", "/two.jpg", "ana@a.example"] {
            assert!(format!("{:?}", one.blocks).contains(kept), "{kept}");
        }
    }
}

/// An entry that is stored with the address of its feed loses it, and is not edited by that.
#[test]
fn the_address_of_the_feed_leaves_an_entry_without_an_edit() {
    let t = TestStore::new();
    let address = "https://a.example/feed?token=secret";
    let feed = t.store.add_feed(&url(address), "A", None).unwrap();
    let entry = || {
        let mut answer = response(&rss(
            "<item><title>One</title><guid>1</guid><link>#one</link>\
             <enclosure url='#' type='image/jpeg' length='1'/>\
             <description>&lt;p>See &lt;a href='#n'>the note&lt;/a> and \
             &lt;a href='/b'>more&lt;/a>.&lt;/p>&lt;blockquote>&lt;img src='#i'>&lt;/blockquote>\
             </description></item>",
        ));
        answer.final_url = url(address);
        let source: &dyn Source = &Test;
        let item = source.parse(&answer).unwrap().items.remove(0);
        NewItem {
            text: plain_text(&item.blocks),
            item_key: item.key,
            link: item.link,
            metadata: item.metadata,
            blocks: item.blocks,
            ..common::item(feed, "")
        }
    };
    let is_clean = |id| {
        let article = t.store.article(id).unwrap().unwrap();
        assert_eq!((article.link, article.metadata.image), (None, None));
        assert!(!format!("{:?}", article.blocks).contains("secret"));
        let text = "See the note and more.";
        assert_eq!(plain_text(&article.blocks), text);
        assert_eq!(article.blocks.len(), 1);
        assert!(format!("{:?}", article.blocks).contains("/b"));
    };
    let old = entry();
    let blocks = serde_json::to_string(&old.blocks).unwrap();
    let metadata = serde_json::to_string(&old.metadata).unwrap();
    let link = old.link.clone().unwrap();
    for part in [&blocks, &metadata, link.as_str()] {
        assert!(part.contains("secret"), "{part}");
    }
    let id = t.created(old);
    is_clean(id);
    // What the version before this rule gave, so that it takes the entry for the same.
    let sql = "SELECT fingerprint FROM item";
    let fingerprint: i64 = t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(fingerprint, 8_584_780_014_613_096_274);
    // As that version stored it.
    t.sql()
        .execute(
            "UPDATE article_content SET blocks = ?1, metadata = ?2",
            [blocks, metadata],
        )
        .unwrap();
    t.sql()
        .execute("UPDATE item SET link = ?1", [link.as_str()])
        .unwrap();
    assert_eq!(t.store.save_item(entry()).unwrap(), Saved::Unchanged(id));
    is_clean(id);
}

/// Whatever a source or an import gives: the store is the last place that every link passes.
#[test]
fn the_store_keeps_no_login_and_no_address_of_the_feed() {
    let t = TestStore::new();
    let own = url("https://a.example/feed?token=secret");
    let feed = t.store.add_feed(&own, "", Some(&own)).unwrap();
    assert_eq!(t.info(feed).site, None);
    t.store.fill_feed(feed, "A", Some(&own)).unwrap();
    let info = t.info(feed);
    assert_eq!((info.own_title.as_str(), info.site), ("A", None));

    let with_login = url("https://user:pw@a.example/1");
    let clean = Some(url("https://a.example/1"));
    let mut new = item(feed, "one");
    new.link = Some(with_login.clone());
    new.discussion = Some(with_login.clone());
    new.metadata.image = common::sourced(with_login, Origin::Feed);
    let id = t.created(new);
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(
        (&article.link, &article.sources[0].discussion),
        (&clean, &clean)
    );
    assert_eq!(article.metadata.image.map(|image| image.value), clean);

    let mut new = item(feed, "two");
    new.discussion = Some(own.clone());
    // The words below a picture leave with it, so they no longer count.
    let kind = BlockKind::Image {
        src: own,
        alt: String::new(),
        caption: vec![Inline::Text("Below it".into())],
    };
    new.blocks.push(Block { id: 1, kind });
    new.text = plain_text(&new.blocks);
    let words = plain_text(&new.blocks[..1]);
    let id = t.created(new);
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(article.sources[0].discussion, None);
    let sql = "SELECT text FROM article_content WHERE article_id = ?1";
    let text: String = t
        .sql()
        .query_row(sql, [id.as_bytes()], |row| row.get(0))
        .unwrap();
    assert_eq!(text, words);
    let count = u32::try_from(words.split_whitespace().count()).unwrap();
    assert_eq!(article.metadata.word_count, count);
}

#[test]
fn a_discussion_counts_as_new_content() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let bytes = |key: &str, discussion: Option<Url>| -> i64 {
        let mut item = item(feed, key);
        item.discussion = discussion;
        let Saved::Created(id) = t.store.save_item(item).unwrap() else {
            panic!("it is new");
        };
        let sql = "SELECT bytes FROM recent_content WHERE article_id = ?1";
        t.sql()
            .query_row(sql, [id.as_bytes()], |row| row.get(0))
            .unwrap()
    };
    let talk = url(&format!("https://talk.example/{}", "x".repeat(1000)));
    let length = i64::try_from(talk.as_str().len()).unwrap();
    assert_eq!(bytes("two", Some(talk)) - bytes("one", None), length);
}

#[test]
fn the_pages_of_substack_and_medium_are_left_alone() {
    let source: &dyn Source = &Test;
    let is_marked = |body: &str| source.parse(&response(body)).unwrap().no_pages;
    for name in ["Substack", " substack\n", "Medium"] {
        assert!(
            is_marked(&rss(&format!("<generator>{name}</generator>"))),
            "{name}"
        );
    }
    for name in ["", "WordPress", "Not Substack", "Mediumish"] {
        assert!(
            !is_marked(&rss(&format!("<generator>{name}</generator>"))),
            "{name}"
        );
    }
    assert!(!is_marked(&rss("")));
}

#[test]
fn an_address_that_holds_a_secret_looks_private() {
    for link in [
        "https://u:p@a.example/feed",
        "https://u@a.example/feed",
        "https://a.example/feed?token=x",
        "https://a.example/feed?auth=x",
        "https://a.example/feed?key=x",
        "https://a.example/feed?a=1&API_KEY=x",
        "https://a.example/feed?access-token=x",
        "https://a.example/feed?feedToken=x",
        "https://a.example/feed?apikey=x",
        "https://a.example/feed?X-Amz-Signature=x",
        "https://a.example/feed/private/x",
        "https://a.example/feed/a1b2c3d4e5f6a7b8c9d0",
        "https://a.example/a1b2c3d4e5f6a7b8c9d0.rss",
    ] {
        assert!(looks_private(&url(link)), "{link}");
    }
    for link in [
        "https://blog.example/feed.xml",
        "https://blog.example/2026/12/a-long-title-with-many-words",
        "https://blog.example/2026/12/a-long-title-with-2026-and-more-words",
        "https://www.youtube.com/feeds/videos.xml?channel_id=UCabcdefghij1234567890ab",
        "https://blog.example/feed?token=",
        "https://blog.example/feed?author=5&keyword=x",
        "https://blog.example/averyveryverylongwordindeed",
        "https://blog.example/20261227202612272026",
        "https://blog.example/privateer/feed",
    ] {
        assert!(!looks_private(&url(link)), "{link}");
    }
}

// The whole path

async fn serve(server: &MockServer, at: &str, body: &str) {
    let answer = ResponseTemplate::new(200).set_body_string(body);
    Mock::given(path(at))
        .respond_with(answer)
        .mount(server)
        .await;
}

fn fetcher(server: &MockServer) -> Fetcher {
    let address = server.address();
    Fetcher::new(HashSet::from([(address.ip().to_string(), address.port())]))
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_feed_says_about_itself_reaches_the_store() {
    let t = TestStore::new();
    let server = MockServer::start().await;
    let entry = "<item><title>One</title><comments>https://talk.example/1</comments></item>";
    let body = rss(&format!("<generator>Substack</generator>{entry}"));
    serve(&server, "/feed", &body).await;
    let link = url(&server.uri()).join("/feed").unwrap();
    let feed = subscribe(&link, &fetcher(&server), &t.store).await.unwrap();
    assert!(t.options(feed).no_pages);
    let id = t.store.latest(1).unwrap()[0].id;
    let article = t.store.article(id).unwrap().unwrap();
    let talk = Some(url("https://talk.example/1"));
    assert_eq!(article.sources[0].discussion, talk);

    // Whoever leaves Substack is asked for pages again.
    server.reset().await;
    serve(&server, "/feed", &rss(entry)).await;
    subscribe(&link, &fetcher(&server), &t.store).await.unwrap();
    assert!(!t.options(feed).no_pages);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresher_fetches_what_is_due() {
    let t = TestStore::new();
    let server = MockServer::start().await;
    for at in ["/a", "/b"] {
        serve(&server, at, &rss("<item><title>One</title></item>")).await;
    }
    let feed = |at| {
        let link = url(&server.uri()).join(at).unwrap();
        t.store.add_feed(&link, at, None).unwrap()
    };
    let (due, later) = (feed("/a"), feed("/b"));
    let in_an_hour = |paused| FetchState {
        next_at: Some(Timestamp::now() + SignedDuration::from_hours(1)),
        paused_until: Some(Timestamp::now() + SignedDuration::from_hours(paused)),
        interval: Some(Duration::from_secs(1234)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(later, &in_an_hour(-1)).unwrap();
    let store = Arc::new(t.reopened());
    let refresher = Refresher::new(
        store.clone(),
        Arc::new(fetcher(&server)),
        Arc::new(Sources::built_in()),
        Arc::new(Pace::new()),
    );
    let day = date(2026, 12, 27);
    let is_empty = |feed| t.store.unread().unwrap().feeds[&feed] == 0;
    refresher.refresh(Which::Due, |_| day, || ()).await.unwrap();
    assert_eq!((is_empty(due), is_empty(later)), (false, true));
    let closed = "SELECT count(*) FROM closed_day WHERE deleted_at IS NULL";
    let closed = |sql: &Connection| sql.query_row(closed, [], |row| row.get::<_, u32>(0));
    // No feed is important, so the set of the day is empty and the day stays open.
    assert_eq!(closed(&t.sql()).unwrap(), 0);

    t.store.set_fetch_state(later, &in_an_hour(1)).unwrap();
    refresher.refresh(Which::All, |_| day, || ()).await.unwrap();
    assert!(is_empty(later), "its server asked for a pause");
    t.store.set_fetch_state(later, &in_an_hour(-1)).unwrap();
    refresher.refresh(Which::All, |_| day, || ()).await.unwrap();
    assert!(!is_empty(later));
    // A fetch does not forget what was measured.
    let interval = t.store.fetch_state(later).unwrap().interval;
    assert_eq!(interval, Some(Duration::from_secs(1234)));

    let turn = refresher.try_start();
    assert!(turn.is_some() && refresher.try_start().is_none());
    drop(turn);
    let turn = refresher.wait().await;
    assert!(refresher.try_start().is_none());
    drop(turn);
    let link = url(&server.uri()).join("/a").unwrap();
    assert_eq!(refresher.subscribe(&link, None).await.unwrap(), due);
}

#[tokio::test]
async fn a_page_takes_a_turn() {
    let t = TestStore::new();
    let server = MockServer::start().await;
    let missing = load_full(Uuid::now_v7(), &fetcher(&server), &Pace::new(), &t.store).await;
    assert!(missing.is_err());
    let pace = Pace::new();
    let turn = {
        // The turn borrows neither the address nor the source.
        let link = url("https://a.example/");
        let sources = Sources::built_in();
        pace.turn(&link, Some(sources.of(&link))).await
    };
    drop(turn);
}
