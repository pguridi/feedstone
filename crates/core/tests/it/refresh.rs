//! A whole refresh: whose turn it is, how often each feed is asked, and which address it has.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{self, TestStore, catalogue_feed, item, paragraph, sourced, url};
use crate::marks;
use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::{ArticleDate, Origin};
use feedstone_core::fetch::{FetchError, Fetcher, Request, Response};
use feedstone_core::images::Images;
use feedstone_core::pipeline::{Pace, PipelineError, Refresher, Which, load_full};
use feedstone_core::settings::{Interval, Settings};
use feedstone_core::sources::{FeedSource, ParsedFeed, Resolution, Source, SourceError, Sources};
use feedstone_core::store::{
    FeedError, FetchState, ListId, NewFeed, NewItem, Outline, Saved, Store, StoreError,
};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use rusqlite::{OptionalExtension, params};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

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
    planned(&t, "damaged", 600);
    let other = planned(&t, "other", 600);
    t.change("UPDATE fetch_state SET next_at = 'x' WHERE feed_id = (SELECT min(id) FROM feed)");
    choose_for_all(&t, Interval::M15);
    assert_eq!(due_in(&t, other), 15);
}

// Two addresses of one feed

fn add(t: &TestStore, link: &str) -> Uuid {
    t.store.add_feed(&url(link), "Title", None).unwrap()
}

/// Two addresses of one feed.
fn both(t: &TestStore) -> (Uuid, Uuid) {
    (
        add(t, "http://a.example/feed"),
        add(t, "https://a.example/feed"),
    )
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

fn top_position(t: &TestStore, feed: Uuid) -> String {
    let sql = "SELECT position FROM folder_feed
        WHERE feed_id = ?1 AND folder_id IS NULL AND deleted_at IS NULL";
    let conn = t.sql();
    conn.query_row(sql, [feed.as_bytes()], |row| row.get(0))
        .unwrap()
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
    let (old, new) = both(&t);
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

/// A feed without a place is shown at the top level, and it stays there when it gets another place.
#[test]
fn a_merge_keeps_an_implicit_place_at_the_top_level() {
    for (old_in, new_in) in [(true, false), (false, true), (true, true), (false, false)] {
        let t = TestStore::new();
        let (old, new) = both(&t);
        let last = add(&t, "https://b.example/feed");
        place(&t, None, last);
        let folder = folder(&t, "Folder");
        for (is_in, feed) in [(old_in, old), (new_in, new)] {
            if is_in {
                place(&t, Some(folder), feed);
            }
        }
        assert_eq!(settle(&t, old, "https://a.example/feed"), new);
        let expected = match (old_in, new_in) {
            (true, true) => vec![Some(folder)],
            // As before: shown at the top level without a row.
            (false, false) => vec![],
            _ => vec![Some(folder), None],
        };
        assert_eq!(places(&t, new), expected.into_iter().collect());
        if old_in != new_in {
            assert!(top_position(&t, new) > top_position(&t, last), "at the end");
        }
    }
}

/// Where the user put it, not at the end.
#[test]
fn a_merge_keeps_the_order_at_the_top_level() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    place(&t, None, old);
    let before = top_position(&t, old);
    settle(&t, old, "https://a.example/feed");
    assert_eq!(top_position(&t, new), before);
}

const PRIVATE: &str = "https://a.example/feed?token=secret";

#[test]
fn a_merge_keeps_every_choice() {
    let t = TestStore::new();
    let old = add(&t, "http://a.example/feed");
    t.store.set_feed_interval(old, Some(Interval::H24)).unwrap();
    t.store.set_feed_private(old, true).unwrap();
    t.store.set_feed_full_page(old, true).unwrap();
    t.store.allow_host(old, "a.example", 80).unwrap();
    let chosen = t.store.feed_options(old).unwrap();
    let new = add(&t, "https://a.example/feed");
    settle(&t, old, "https://a.example/feed");
    assert_eq!(t.store.feed_options(new).unwrap(), chosen);
}

/// The feed that stays keeps its own choices, but nothing private is ever made public.
#[test]
fn a_merge_changes_no_choice_that_was_made() {
    for (old_private, new_private) in [(true, false), (false, true), (false, false)] {
        let t = TestStore::new();
        let (old, new) = both(&t);
        for (feed, private, interval) in [
            (old, old_private, Interval::H1),
            (new, new_private, Interval::H3),
        ] {
            t.store.set_feed_private(feed, private).unwrap();
            t.store.set_feed_interval(feed, Some(interval)).unwrap();
        }
        settle(&t, old, "https://a.example/feed");
        let chosen = t.store.feed_options(new).unwrap();
        assert_eq!(chosen.private, old_private || new_private);
        assert_eq!(chosen.interval, Some(Interval::H3));
    }
}

/// Home shows these titles, by name, and whether each was read.
fn assert_home(t: &TestStore, expected: &[(&str, bool)]) {
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    let all = home.priority.iter().chain(&home.rest.items);
    let mut shown: Vec<_> = all
        .map(|one| (one.title.as_deref().unwrap(), one.read))
        .collect();
    shown.sort();
    assert_eq!(shown, expected);
}

/// The saved text stays behind with the old feed, and the article that is in Saved now has its own.
#[test]
fn the_text_that_stands_for_a_saved_one_is_never_dropped() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    // Without a link, or both would be one story before the feeds are one.
    let version = |feed: Uuid, text: &str| NewItem {
        text: text.into(),
        blocks: paragraph(text.into()),
        link: None,
        ..item(feed, "saved")
    };
    let id = t.created(version(new, "One lamp."));
    let saved = t.created(version(old, "What the old feed said."));
    t.store.set_saved(saved, true).unwrap();
    assert!(!t.store.article(id).unwrap().unwrap().saved);
    settle(&t, old, "https://a.example/feed");
    assert!(t.store.article(id).unwrap().unwrap().saved);
    t.store.save_item(version(new, "Two lamps.")).unwrap();
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), "One lamp.");
    t.store.set_saved(id, false).unwrap();
    let kept = t.store.kept_versions(id).unwrap();
    assert_eq!(plain_text(&kept[0].blocks), "One lamp.");
    assert!(kept[0].is_saved);
}

#[test]
fn a_new_owner_is_remembered_when_two_feeds_become_one() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    // Following again a feed that works is no new owner.
    add(&t, "http://a.example/feed");
    assert_eq!(t.owner(old), None);
    change(&t, old, |state| state.stopped_at = Some(Timestamp::now()));
    add(&t, "http://a.example/feed");
    let at = t.owner(old);
    assert!(at.is_some() && t.owner(new).is_none());
    settle(&t, old, "https://a.example/feed");
    assert_eq!(t.owner(new), at);
}

/// Also each earlier one, so that the text of a buyer does not become one of the feed's own.
#[test]
fn every_owner_is_remembered_when_two_feeds_become_one() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let save = |feed: Uuid, text: &str| {
        t.store
            .save_item(NewItem {
                text: text.into(),
                blocks: paragraph(text.into()),
                ..item(feed, "one")
            })
            .unwrap()
    };
    let get_new_owner = || {
        change(&t, old, |state| state.stopped_at = Some(Timestamp::now()));
        add(&t, "http://a.example/feed");
    };
    let Saved::Created(id) = save(old, "One lamp.") else {
        panic!("not created");
    };
    t.store.set_saved(id, true).unwrap();
    get_new_owner();
    save(old, "A lie.");
    get_new_owner();
    settle(&t, old, "https://a.example/feed");
    assert_eq!(followed(&t), [new]);
    t.store.set_saved(id, false).unwrap();
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), "One lamp.");
    assert_eq!(article.history.count, 0);
}

/// A library from before migration 015 knows only the last owner, and that it may not be the only one.
#[test]
fn what_is_not_known_about_owners_is_remembered_when_two_feeds_become_one() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let save = |text: &str| {
        let item = NewItem {
            text: text.into(),
            blocks: paragraph(text.into()),
            ..item(old, "one")
        };
        t.store.save_item(item).unwrap()
    };
    let get_new_owner = || {
        change(&t, old, |state| state.stopped_at = Some(Timestamp::now()));
        add(&t, "http://a.example/feed");
    };
    let Saved::Created(id) = save("One lamp.") else {
        panic!("not created");
    };
    t.store.set_saved(id, true).unwrap();
    get_new_owner();
    save("A lie.");
    get_new_owner();
    t.sql().execute_batch(common::BACK_TO_VERSION_14).unwrap();
    let t = t.copy();
    settle(&t, old, "https://a.example/feed");
    assert_eq!(followed(&t), [new]);
    t.store.set_saved(id, false).unwrap();
    let article = t.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), "One lamp.");
    assert_eq!(article.history.count, 0);
}

/// The other article was only read, so nobody saved this text.
#[test]
fn a_text_that_stands_for_one_that_was_not_saved_has_no_mark() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let version = |feed: Uuid, text: &str| NewItem {
        text: text.into(),
        blocks: paragraph(text.into()),
        link: None,
        ..item(feed, "read")
    };
    let id = t.created(version(new, "One lamp."));
    let read = t.created(version(old, "What the old feed said."));
    t.store.mark_read(read).unwrap();
    settle(&t, old, "https://a.example/feed");
    t.store.save_item(version(new, "Two lamps.")).unwrap();
    let kept = t.store.kept_versions(id).unwrap();
    assert!(kept.len() == 1 && !kept[0].is_saved);
}

#[test]
fn a_merge_keeps_what_was_read_done_and_saved() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    // The same story with another key in the other feed.
    let mut other_key = item(new, "by link");
    other_key.item_key = "another".into();
    t.created(dated(other_key, 1));
    for key in ["read", "done", "saved", "new"] {
        t.created(item(new, key));
    }
    for key in [
        "read",
        "done",
        "saved",
        "new",
        "by link",
        "gone, unread",
        "gone, read",
    ] {
        let mut story = item(old, key);
        if key == "by link" {
            story = dated(story, 1);
        }
        let article = t.created(story);
        match key {
            "read" | "by link" | "gone, read" => t.store.mark_read(article).unwrap(),
            "done" => t.store.set_done(article, true).unwrap(),
            "saved" => t.store.set_saved(article, true).unwrap(),
            _ => {}
        }
    }
    settle(&t, old, "https://a.example/feed");
    let expected = [
        ("by link", true),
        // The feed no longer lists these.
        ("gone, read", true),
        ("gone, unread", false),
        ("new", false),
        ("read", true),
        ("saved", false),
    ];
    assert_home(&t, &expected);
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    let mut shown = home.priority.iter().chain(&home.rest.items);
    let saved = shown.find(|one| one.title.as_deref() == Some("saved"));
    assert!(saved.unwrap().saved);

    // The next answer finds the articles that came along.
    let again = t.store.save_item(item(new, "gone, read")).unwrap();
    assert!(matches!(again, Saved::Unchanged(_)), "{again:?}");
}

fn dated(mut item: NewItem, day: i8) -> NewItem {
    let at = date(2026, 12, day).at(10, 0, 0, 0).in_tz("UTC").unwrap();
    let published = ArticleDate {
        at: at.timestamp(),
        exact: true,
    };
    item.metadata.published = sourced(published, Origin::Feed);
    item
}

/// An episode of a podcast that has one link, and one title or none, for all.
fn episode(feed: Uuid, key: &str, title: Option<&str>, day: i8) -> NewItem {
    let mut episode = item(feed, key);
    episode.link = Some(url("https://a.example/show"));
    episode.metadata.title = title.and_then(|title| sourced(title.into(), Origin::Feed));
    dated(episode, day)
}

/// What the user did to an article or its story: read, done and saved.
fn done_to(t: &TestStore, article: Uuid) -> [bool; 3] {
    let sql = "SELECT read_at IS NOT NULL, done_at IS NOT NULL, saved_at IS NOT NULL
        FROM item_state JOIN article ON article_id = ifnull(lead_id, article.id)
        WHERE article.id = ?1";
    let conn = t.sql();
    let row = conn.query_row(sql, [article.as_bytes()], |row| {
        Ok([row.get(0)?, row.get(1)?, row.get(2)?])
    });
    row.optional().unwrap().unwrap_or_default()
}

fn on_home(t: &TestStore) -> usize {
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    home.priority.len() + home.rest.items.len()
}

/// By ID, and without the same ID by the date.
#[test]
fn a_merge_tells_the_episodes_of_a_podcast_apart() {
    for title in [Some("The Show"), None] {
        for new_ids in ["ep", "other"] {
            let t = TestStore::new();
            let (old, new) = both(&t);
            let add = |feed: Uuid, ids: &str| -> Vec<Uuid> {
                let all = (1..=4).map(|n| episode(feed, &format!("{ids}{n}"), title, n));
                all.map(|one| t.created(one)).collect()
            };
            let (olds, news) = (add(old, "ep"), add(new, new_ids));
            t.store.set_done(olds[0], true).unwrap();
            t.store.mark_read(olds[1]).unwrap();
            settle(&t, old, "https://a.example/feed");
            let states: Vec<_> = news.iter().map(|one| done_to(&t, *one)).collect();
            let (done, read) = ([false, true, false], [true, false, false]);
            let expected = [done, read, [false; 3], [false; 3]];
            assert_eq!(states, expected, "{title:?} {new_ids}");
            assert_eq!(on_home(&t), 3, "{title:?} {new_ids}");
        }
    }
}

/// The ID counts more than a link and a title that another entry has.
#[test]
fn a_merge_looks_at_the_id_first() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let read = t.created(episode(old, "1", Some("Show"), 1));
    t.store.mark_read(read).unwrap();
    let same_id = t.created(episode(new, "1", Some("Show"), 2));
    let same_date = t.created(episode(new, "2", Some("Show"), 1));
    settle(&t, old, "https://a.example/feed");
    assert!(done_to(&t, same_id)[0]);
    assert!(!done_to(&t, same_date)[0]);
}

/// Several that fit, or no date: nothing is guessed, but what was saved is still there.
#[test]
fn a_merge_carries_nothing_over_in_doubt_and_loses_nothing_saved() {
    // The IDs and days of the entries in the old and in the new feed. Day 0 is no date.
    let cases: [(&[_], &[_]); 5] = [
        (&[("a", 1), ("b", 1)], &[("c", 1)]),
        (&[("a", 1)], &[("c", 1), ("d", 1)]),
        (&[("a", 1), ("b", 1)], &[("c", 1), ("d", 1)]),
        (&[("a", 0)], &[("c", 0)]),
        (&[("a", 0)], &[("c", 1)]),
    ];
    for (olds, news) in cases {
        let t = TestStore::new();
        let (old, new) = both(&t);
        let add = |feed: Uuid, all: &[(&str, i8)]| -> Vec<Uuid> {
            let add_one = |(key, day): &(&str, i8)| {
                let one = item(feed, key);
                let article = t.created(if *day > 0 { dated(one, *day) } else { one });
                // Only now, or entries that look the same would become one article.
                let sql = "UPDATE item SET title_key = 'show', normalized_link = 'show'
                    WHERE article_id = ?1";
                t.sql().execute(sql, [article.as_bytes()]).unwrap();
                article
            };
            all.iter().map(add_one).collect()
        };
        let (olds_ids, news_ids) = (add(old, olds), add(new, news));
        for article in &olds_ids {
            // Not done, or Home would not show the old ones anyway.
            t.store.mark_read(*article).unwrap();
            t.store.set_saved(*article, true).unwrap();
        }
        settle(&t, old, "https://a.example/feed");
        for article in &news_ids {
            assert_eq!(done_to(&t, *article), [false; 3], "{olds:?} {news:?}");
        }
        assert_eq!(on_home(&t), news.len(), "{olds:?} {news:?}");
        let saved = t.store.saved(None).unwrap().items;
        let mut saved: Vec<_> = saved.iter().map(|one| one.id).collect();
        saved.sort();
        assert_eq!(saved, olds_ids, "{olds:?} {news:?}");
    }
}

/// Several with one ID and one date, which nothing else tells apart from the one there.
#[test]
fn a_merge_carries_nothing_over_when_an_id_and_a_date_fit_several() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let add = |feed: Uuid, name: &str| {
        let article = t.created(dated(item(feed, name), 1));
        let sql = "UPDATE item SET item_key = 'one' WHERE article_id = ?1";
        t.sql().execute(sql, [article.as_bytes()]).unwrap();
        article
    };
    for name in ["A", "B"] {
        t.store.mark_read(add(old, name)).unwrap();
    }
    let there = add(new, "C");
    settle(&t, old, "https://a.example/feed");
    assert_eq!(done_to(&t, there), [false; 3]);
    assert_eq!(on_home(&t), 1);
}

/// One article with two IDs that two articles of the other feed have: neither is surely the one.
#[test]
fn a_merge_carries_nothing_over_when_two_claim_one_article() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    // Without links, or two of them would be one story already.
    let add = |feed: Uuid, id: &str| {
        let one = item(feed, id);
        t.created(dated(NewItem { link: None, ..one }, 1))
    };
    let (read, done) = (add(old, "A"), add(old, "B"));
    t.store.mark_read(read).unwrap();
    t.store.set_done(done, true).unwrap();
    let there = add(new, "A");
    let sql = "INSERT INTO item (
            feed_id, item_key, article_id, link, normalized_link, title_key, published, fingerprint
        )
        SELECT ?1, item_key, ?2, link, normalized_link, title_key, published, fingerprint
        FROM item WHERE article_id = ?3";
    let values = params![new.as_bytes(), there.as_bytes(), done.as_bytes()];
    t.sql().execute(sql, values).unwrap();
    settle(&t, old, "https://a.example/feed");
    assert_eq!(done_to(&t, there), [false; 3]);
}

/// What is damaged only helps to match, so its article comes along.
#[test]
fn a_merge_brings_an_article_with_a_damaged_title_along() {
    let t = TestStore::new();
    let (old, _) = both(&t);
    t.created(item(old, "One"));
    t.change("UPDATE item SET title_key = CAST(x'ff' AS TEXT)");
    settle(&t, old, "https://a.example/feed");
    assert_eq!(on_home(&t), 1);
}

/// An entry that the other feed no longer has comes along, also when only its date tells it apart.
#[test]
fn a_merge_brings_an_old_episode_along() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let gone = t.created(episode(old, "1", Some("Show"), 1));
    t.created(episode(new, "2", Some("Show"), 2));
    settle(&t, old, "https://a.example/feed");
    assert_eq!(on_home(&t), 2);
    assert_eq!(done_to(&t, gone), [false; 3]);
}

/// A feed that gives an entry a new ID has two rows for one article. That is not two that fit.
#[test]
fn a_merge_counts_articles_and_not_ids() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let read = t.created(dated(item(old, "Story"), 1));
    t.store.mark_read(read).unwrap();
    let mut again = dated(item(old, "Story"), 1);
    again.item_key = "second ID".into();
    let again = t.store.save_item(again).unwrap();
    assert!(
        matches!(again, Saved::Unchanged(id) if id == read),
        "{again:?}"
    );
    let mut other = dated(item(new, "Story"), 1);
    other.item_key = "third ID".into();
    let other = t.created(other);
    settle(&t, old, "https://a.example/feed");
    assert_eq!(done_to(&t, other), [true, false, false]);
    assert_eq!(on_home(&t), 1);
}

/// Some feeds give one link to all their items, or use an ID again.
#[test]
fn a_merge_takes_no_other_story_for_the_same() {
    let t = TestStore::new();
    let (old, new) = both(&t);
    let story = |feed: Uuid, key: &str, title: &str, link: &str| {
        let mut story = item(feed, title);
        story.item_key = key.into();
        story.link = Some(url(link));
        t.created(story)
    };
    let shared = "https://a.example/changes";
    let read = [
        story(old, "1", "One link", shared),
        story(old, "7", "First use of the ID", "https://a.example/first"),
    ];
    for article in read {
        t.store.mark_read(article).unwrap();
    }
    story(new, "2", "Same link", shared);
    story(new, "7", "Second use of the ID", "https://a.example/second");
    settle(&t, old, "https://a.example/feed");
    let expected = [
        ("First use of the ID", true),
        ("One link", true),
        ("Same link", false),
        ("Second use of the ID", false),
    ];
    assert_home(&t, &expected);
}

/// An open list of folders knows a feed without a place by the ID of the feed.
#[test]
fn an_implicit_place_keeps_its_id() {
    let id_of = |t: &TestStore, feed: Uuid| {
        let sql = "SELECT id FROM folder_feed
            WHERE feed_id = ?1 AND folder_id IS NULL AND deleted_at IS NULL";
        let conn = t.sql();
        let id = conn.query_row(sql, [feed.as_bytes()], |row| row.get::<_, [u8; 16]>(0));
        Uuid::from_bytes(id.unwrap())
    };
    for case in ["none", "deleted", "used"] {
        let t = TestStore::new();
        let (old, new) = both(&t);
        place(&t, Some(folder(&t, "Folder")), old);
        let sql = "INSERT INTO folder_feed
                (id, folder_id, feed_id, position, updated_at, device_id, deleted_at)
            SELECT ?1, ?2, ?1, '5', '2026-01-01T00:00:00.000000000Z', id, ?3 FROM device";
        let elsewhere = folder(&t, "Elsewhere");
        let deleted = (case == "deleted").then_some("2026-01-01T00:00:00.000000000Z");
        if case == "used" {
            // The one that goes is at the top level then, and the other one is not.
            t.change("UPDATE folder_feed SET deleted_at = updated_at");
        }
        if case != "none" {
            let values = params![new.as_bytes(), elsewhere.as_bytes(), deleted];
            t.sql().execute(sql, values).unwrap();
        }
        settle(&t, old, "https://a.example/feed");
        assert_eq!(id_of(&t, new) == new, case != "used", "{case}");
        assert_eq!(places(&t, new).len(), 2, "{case}");
    }
}

/// Also when a source gives it, or the feed answers from another host.
#[test]
fn the_site_is_never_an_old_address_of_the_feed() {
    let t = TestStore::new();
    let old = url("http://a.example/feed/?token=secret");
    let feed = t.store.add_feed(&url(PRIVATE), "", Some(&old)).unwrap();
    assert_eq!(t.info(feed).site, None);
    t.store.fill_feed(feed, "Pier", Some(&old)).unwrap();
    assert_eq!(t.info(feed).site, None);
}

/// A feed may go on to write the address that it had before.
#[test]
fn no_link_of_an_article_is_an_old_address_of_its_feed() {
    let t = TestStore::new();
    let feed = add(&t, "http://me:pass@a.example/feed/?token=secret");
    assert_eq!(settle(&t, feed, PRIVATE), feed);
    let link_of = |link: &str| {
        let mut entry = item(feed, link);
        entry.link = Some(url(link));
        t.store
            .save_items(vec![entry], Some(&url(PRIVATE)))
            .unwrap();
        let sql = "SELECT link FROM item WHERE item_key = ?1";
        let found = t
            .sql()
            .query_row(sql, [link], |row| row.get::<_, Option<String>>(0));
        found.unwrap()
    };
    for own in [
        PRIVATE,
        "http://a.example/feed?token=secret",
        "http://a.example/feed/?token=secret",
        "https://a.example/feed/?token=secret#top",
        "http://a.example:80/feed?token=secret",
    ] {
        assert_eq!(link_of(own), None, "{own}");
    }
    for other in [
        "https://a.example/feed?token=other",
        "https://a.example/feed/1?token=secret",
        "https://b.example/feed?token=secret",
        "http://a.example:8080/feed?token=secret",
    ] {
        assert_eq!(link_of(other).as_deref(), Some(other));
    }
}

#[test]
fn neither_the_site_nor_the_comments_are_an_old_address_of_a_feed() {
    for (old, is_own) in [
        ("http://a.example/feed?token=secret", true),
        ("https://a.example/feed/?token=secret", true),
        ("https://a.example/about", false),
    ] {
        let item = format!("<item><title>T</title><comments>{old}</comments></item>");
        let feed = parsed(
            PRIVATE,
            &format!("<title>Pier</title><link>{old}</link>{item}"),
        );
        let expected = (!is_own).then(|| url(old));
        assert_eq!(feed.site, expected, "{old}");
        assert_eq!(feed.items[0].discussion, expected, "{old}");
    }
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
/// Its articles, what was read, and what was chosen are all with the feed that is followed.
#[test]
fn a_removed_feed_gives_its_address_away() {
    let t = TestStore::new();
    let removed = add(&t, "https://a.example/feed");
    t.store.set_feed_name(removed, Some("Before")).unwrap();
    t.store.remove_feed(removed).unwrap();

    let feed = add(&t, "http://a.example/feed");
    let folder = folder(&t, "Now");
    place(&t, Some(folder), feed);
    t.store.set_feed_name(feed, Some("Now")).unwrap();
    t.store.set_feed_private(feed, true).unwrap();
    let chosen = t.store.feed_options(feed).unwrap();
    t.created(item(feed, "One"));
    let home = || t.store.home(Timestamp::now(), TODAY, None).unwrap();
    let before = format!("{:?}", home());
    assert!(before.contains("One"));

    assert_eq!(settle(&t, feed, "https://a.example/feed"), feed);
    assert_eq!(address(&t, feed), "https://a.example/feed");
    assert_eq!(followed(&t), [feed]);
    assert_eq!(format!("{:?}", home()), before);
    assert_eq!(t.store.feed_options(feed).unwrap(), chosen);
    assert_eq!(t.info(feed).title, "Now");
    assert_eq!(places(&t, feed), [Some(folder)].into());

    // The removed one has the old address, and following that leads to the feed that is there.
    assert_eq!(add(&t, "http://a.example/feed"), removed);
    assert_eq!(settle(&t, removed, "https://a.example/feed"), feed);
    assert_eq!(followed(&t), [feed]);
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
#[derive(Default)]
struct Test {
    id: &'static str,
    gap: Duration,
    ports: Vec<u16>,
    /// Where the feed of each link that ends in `/profile` is.
    leads_to: Option<Url>,
    /// What to ask for that instead. The answer is the address.
    asks: Option<Url>,
    more: Vec<Url>,
    more_panics: bool,
    panics: bool,
    /// Whether it panics already when it is asked whether it reads one of these feeds.
    reads_panics: bool,
    /// Hosts with a public name, and the port of this computer that answers for each.
    names: HashMap<String, u16>,
    /// Closed once the feeds may be read. Until then each is in the middle of that.
    reading: Option<Arc<Semaphore>>,
    /// How many small and how many large feeds are read now.
    read: [Arc<Waiting>; 2],
}

impl Test {
    fn with_gap(ms: u64) -> Test {
        Test {
            id: "test",
            gap: Duration::from_millis(ms),
            ..Test::default()
        }
    }
    /// Reads these feeds.
    fn of(feeds: &[Url]) -> Test {
        Test {
            id: "test",
            ports: feeds.iter().filter_map(Url::port).collect(),
            ..Test::default()
        }
    }
}

impl Source for Test {
    fn id(&self) -> &'static str {
        self.id
    }
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let is_profile = link.path() == "/profile";
        let ask = self.asks.as_ref();
        let ask = ask.map(|url| Resolution::Ask(FeedSource.plan(url)));
        let feed = self.leads_to.clone().map(Resolution::Feed);
        ask.or(feed).filter(|_| is_profile)
    }
    fn read_answer(&self, _link: &Url, answer: &Response) -> Result<Url, SourceError> {
        answer.body.parse().map_err(|_| SourceError::NotAFeed)
    }
    fn reads(&self, feed: &Url) -> bool {
        let reads = feed.port().is_some_and(|port| self.ports.contains(&port));
        assert!(!(reads && self.reads_panics), "a panic on purpose");
        reads || self.names.contains_key(feed.host_str().unwrap_or_default())
    }
    fn plan(&self, feed: &Url) -> Request {
        assert!(!self.panics, "a panic on purpose");
        match self.names.get(feed.host_str().unwrap_or_default()) {
            Some(port) => FeedSource.plan(&url(&format!("http://127.0.0.1:{port}{}", feed.path()))),
            None => FeedSource.plan(feed),
        }
    }
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let read = &self.read[usize::from(response.body.len() > LARGE)];
        read.begin();
        if let Some(reading) = &self.reading {
            while !reading.is_closed() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let parsed = FeedSource.parse(response);
        read.end();
        parsed
    }
    fn more(&self, _feed: &ParsedFeed) -> Vec<Request> {
        assert!(!self.more_panics, "a panic on purpose");
        self.more.iter().map(|url| FeedSource.plan(url)).collect()
    }
    /// The points of all items are the sum of the numbers in the answers.
    fn parse_more(&self, feed: &mut ParsedFeed, answers: &[Response]) {
        let numbers = answers.iter().filter(|answer| answer.status == 200);
        let points = numbers
            .map(|answer| answer.body.parse::<u32>().expect("a number"))
            .sum();
        for item in &mut feed.items {
            item.points = Some(points);
        }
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
    let first = pace.turn(&link, None).await;
    let _second = pace.turn(&link, None).await;
    let wait = async |name: &'static str, source: Option<&dyn Source>| {
        let _turn = pace.turn(&link, source).await;
        order.lock().unwrap().push(name);
    };
    let mut feed_1 = Box::pin(wait("feed 1", Some(&source)));
    let mut feed_2 = Box::pin(wait("feed 2", Some(&source)));
    let mut page = Box::pin(wait("page", None));
    // Each stands in the queue from the first look at it.
    assert!(waits(&mut feed_1).await && waits(&mut feed_2).await && waits(&mut page).await);
    // Only one turn at a time, so that the order shows.
    drop(first);
    tokio::join!(feed_1, feed_2, page);
    assert_eq!(*order.lock().unwrap(), ["page", "feed 1", "feed 2"]);
}

#[tokio::test]
async fn a_source_with_a_gap_is_asked_once_at_a_time() {
    let pace = Pace::new();
    let gap = Duration::from_millis(100);
    let source = Test::with_gap(100);
    let mut turn = pace.turn(&url("https://a.example/"), Some(&source)).await;
    // A page and another source do not wait for it.
    let other = Test {
        id: "other",
        ..Test::with_gap(100)
    };
    assert!(!waits(pace.turn(&url("https://a.example/"), None)).await);
    assert!(!waits(pace.turn(&url("https://d.example/"), Some(&other))).await);
    for host in ["https://b.example/", "https://c.example/"] {
        let host = url(host);
        let mut next = Box::pin(pace.turn(&host, Some(&source)));
        // Longer than the gap, which begins only at the end of the one before.
        assert!(timeout(gap * 2, &mut next).await.is_err());
        let end = Instant::now();
        drop(turn);
        turn = next.await;
        assert!(end.elapsed() >= gap);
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

// Whole refreshes

const TODAY: Date = date(2026, 12, 27);

/// Only for what never happens: nothing that is tested depends on it.
const NEVER: Duration = Duration::from_mins(2);

/// A server whose answers wait until the test opens it. What happens before that did not wait for
/// them, however slow the computer is.
struct Held {
    feed: Url,
    /// One for each answer that may go. Once it is closed, all may.
    gate: Arc<Semaphore>,
    waiting: Arc<Waiting>,
}

/// How many requests wait for an answer now, and the most that ever did.
#[derive(Default)]
struct Waiting(Mutex<(usize, usize)>);

impl Waiting {
    fn begin(&self) {
        let mut count = self.0.lock().unwrap();
        count.0 += 1;
        count.1 = count.1.max(count.0);
    }
    fn end(&self) {
        self.0.lock().unwrap().0 -= 1;
    }
    fn now(&self) -> usize {
        self.0.lock().unwrap().0
    }
    fn most(&self) -> usize {
        self.0.lock().unwrap().1
    }
}

impl Held {
    fn open(&self) {
        self.gate.close();
    }

    /// Lets one answer go, the one that waits longest.
    fn answer_one(&self) {
        self.gate.add_permits(1);
    }
}

/// Reads the path that a request asks for. `None` when it ends too early.
async fn asked_path(stream: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        if stream.read_buf(&mut request).await.ok()? == 0 {
            return None;
        }
    }
    let request = String::from_utf8(request).ok()?;
    Some(request.split(' ').nth(1)?.to_owned())
}

/// An answer in full, for `World::held`.
fn answer(kind: &str, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n"
    );
    [head.as_bytes(), body].concat()
}

/// Servers on this computer, and an app that may reach them.
struct World {
    t: TestStore,
    store: Arc<Store>,
    pace: Arc<Pace>,
    servers: Vec<MockServer>,
    ports: HashSet<(String, u16)>,
    /// See `World::public`.
    names: HashMap<String, u16>,
    /// When each request arrived, and at which port and path.
    log: Arc<Mutex<Vec<(Instant, String)>>>,
    /// Those of all servers that hold their answers.
    waiting: Arc<Waiting>,
    /// The time limit of a request, when it is not the usual one.
    limit: Option<Duration>,
}

impl World {
    fn new() -> World {
        let t = TestStore::new();
        World {
            store: Arc::new(t.reopened()),
            t,
            // Whoever holds its answer keeps its place, however slow the computer is.
            pace: Arc::new(Pace::new().patient_for(NEVER)),
            servers: vec![],
            ports: HashSet::new(),
            names: HashMap::new(),
            log: Arc::default(),
            waiting: Arc::default(),
            limit: None,
        }
    }

    /// A server that answers everything with this. Gives the address of its feed.
    async fn server(
        &mut self,
        answer: impl Fn(&str) -> ResponseTemplate + Send + Sync + 'static,
    ) -> Url {
        // Not from the pool of the library, whose servers may still get requests of another test.
        let server = MockServer::builder().start().await;
        let port = server.address().port();
        let log = self.log.clone();
        let answer = move |request: &wiremock::Request| {
            let path = request.url.path();
            log.lock()
                .unwrap()
                .push((Instant::now(), format!("{port}{path}")));
            answer(path)
        };
        Mock::given(any()).respond_with(answer).mount(&server).await;
        self.servers.push(server);
        self.ports.insert(("127.0.0.1".into(), port));
        url(&format!("http://127.0.0.1:{port}/feed"))
    }

    /// A server that always gives this feed after a while.
    async fn feed(&mut self, xml: String, delay_ms: u64) -> Url {
        let delay = Duration::from_millis(delay_ms);
        self.server(move |_| ok(&xml).set_delay(delay)).await
    }

    /// A server that holds each answer until it is opened, except those of paths that are `free`. An
    /// empty answer hangs up.
    async fn held(
        &mut self,
        free: &'static str,
        answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
    ) -> Held {
        self.held_for(free, answer, Duration::ZERO).await
    }

    /// The same for all paths, but after its answer the server says nothing more and does not hang up.
    async fn stalling(&mut self, answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> Held {
        self.held_for("", answer, NEVER).await
    }

    /// Hangs up so long after its answer.
    async fn held_for(
        &mut self,
        free: &'static str,
        answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
        stays: Duration,
    ) -> Held {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        self.ports.insert(("127.0.0.1".into(), port));
        let held = Held {
            feed: url(&format!("http://127.0.0.1:{port}/feed")),
            gate: Arc::new(Semaphore::new(0)),
            waiting: Arc::default(),
        };
        let (log, answer) = (self.log.clone(), Arc::new(answer));
        let gate = held.gate.clone();
        let waiting = [held.waiting.clone(), self.waiting.clone()];
        // It ends with the runtime of the test.
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (log, answer) = (log.clone(), answer.clone());
                let (gate, waiting) = (gate.clone(), waiting.clone());
                tokio::spawn(async move {
                    let Some(path) = asked_path(&mut stream).await else {
                        return;
                    };
                    let place = (Instant::now(), format!("{port}{path}"));
                    if path == free {
                        log.lock().unwrap().push(place);
                    } else {
                        waiting.iter().for_each(|waiting| waiting.begin());
                        log.lock().unwrap().push(place);
                        if let Ok(permit) = gate.acquire().await {
                            permit.forget();
                        }
                        // Before the answer, after which the next one may come.
                        waiting.iter().for_each(|waiting| waiting.end());
                    }
                    let _ = stream.write_all(&answer(&path)).await;
                    sleep(stays).await;
                });
            }
        });
        held
    }

    /// Several servers that each hold this feed.
    async fn held_feeds(&mut self, count: usize, title: &'static str) -> Vec<Held> {
        let mut feeds = vec![];
        for _ in 0..count {
            feeds.push(self.held_feed(title).await);
        }
        feeds
    }

    /// A server that holds this feed.
    async fn held_feed(&mut self, title: &'static str) -> Held {
        let xml = move |_: &str| answer("application/rss+xml", rss(&[title]).as_bytes());
        self.held("", xml).await
    }

    fn fetcher(&self) -> Arc<Fetcher> {
        let fetcher = Fetcher::new(self.ports.clone());
        Arc::new(match self.limit {
            // These hosts may still use http.
            Some(limit) => fetcher.https_only(limit),
            None => fetcher,
        })
    }

    fn refresher(&self, sources: Vec<Test>) -> Arc<Refresher> {
        Arc::new(self.new_refresher(sources))
    }

    fn new_refresher(&self, sources: Vec<Test>) -> Refresher {
        let sources = sources.into_iter().map(|source| Box::new(source) as _);
        Refresher::new(
            self.store.clone(),
            self.fetcher(),
            Arc::new(Sources::new(sources.collect())),
            self.pace.clone(),
        )
    }

    /// Subscribes without asking the feed.
    fn follow(&self, feed: &Url) -> Uuid {
        self.t.store.add_feed(feed, "Pier", None).unwrap()
    }

    /// Like `follow`, with a feed that worked the last time and is due again.
    fn follow_working(&self, feed: &Url) -> Uuid {
        let id = self.follow(feed);
        self.make_due(id);
        id
    }

    /// One of these two.
    fn follow_as(&self, feed: &Url, worked: bool) -> Uuid {
        match worked {
            true => self.follow_working(feed),
            false => self.follow(feed),
        }
    }

    /// The address of a feed on a host with this public name, for which the server on a port answers.
    fn named(&mut self, host: &str, port: u16, path: &str) -> Url {
        self.names.insert(host.into(), port);
        url(&format!("https://{host}/{path}"))
    }

    fn make_due(&self, feed: Uuid) {
        change(&self.t, feed, |state| {
            state.next_at = Some(Timestamp::now() - minutes(1));
            state.interval = Some(Duration::from_mins(30));
        });
    }

    fn state(&self, feed: Uuid) -> FetchState {
        self.t.store.fetch_state(feed).unwrap()
    }

    /// When a feed was asked for, or anything else on its server.
    fn asked(&self, feed: &Url) -> Vec<Instant> {
        let port = feed.port().unwrap().to_string();
        let log = self.log.lock().unwrap();
        let hits = log
            .iter()
            .filter(|(_, at)| at.split('/').next() == Some(&port));
        hits.map(|(at, _)| *at).collect()
    }

    fn times(&self) -> Vec<Instant> {
        self.log.lock().unwrap().iter().map(|(at, _)| *at).collect()
    }

    fn titles(&self) -> Vec<String> {
        let latest = self.t.store.latest(100).unwrap();
        latest
            .into_iter()
            .filter_map(|article| article.title)
            .collect()
    }
}

/// Refreshes on one day, without telling anybody.
async fn run(refresher: &Refresher, which: Which) -> bool {
    let refreshed = refresher.refresh(which, |_| TODAY, || ());
    refreshed.await.unwrap()
}

/// Does the same in the background.
fn spawn(refresher: &Arc<Refresher>, which: Which) -> JoinHandle<bool> {
    let refresher = refresher.clone();
    tokio::spawn(async move { run(&refresher, which).await })
}

fn ok(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "application/rss+xml")
}

fn status(status: u16) -> ResponseTemplate {
    ResponseTemplate::new(status)
}

/// As in a hotel.
fn login_page() -> ResponseTemplate {
    status(200).set_body_raw("<html><body>Room number?</body></html>", "text/html")
}

/// What a feed gives that cannot be reached: an answer that breaks off counts the same.
fn broken() -> ResponseTemplate {
    status(200).insert_header("content-encoding", "zstd")
}

fn redirect(to: &str) -> ResponseTemplate {
    status(302).insert_header("location", to)
}

fn rss(titles: &[&str]) -> String {
    let items = titles.iter().map(|title| {
        format!(
            "<item><title>{title}</title><guid>{title}</guid><description>Text</description></item>"
        )
    });
    let items: String = items.collect();
    format!(
        "<rss version='2.0'><channel><title>Pier</title><link>https://pier.example/</link>{items}</channel></rss>"
    )
}

/// A feed whose posts are from so many minutes ago.
fn posts(ago: &[i64]) -> String {
    let now = Timestamp::now();
    let posts = ago.iter().map(|ago| {
        let at = now - minutes(*ago);
        format!("<entry><title>{ago}</title><id>{ago}</id><published>{at}</published></entry>")
    });
    let posts: String = posts.collect();
    format!("<feed xmlns='http://www.w3.org/2005/Atom'><title>Pier</title>{posts}</feed>")
}

#[tokio::test(flavor = "multi_thread")]
async fn six_feeds_are_asked_at_once() {
    let mut world = World::new();
    let feeds = world.held_feeds(14, "One").await;
    for held in &feeds {
        world.follow_working(&held.feed);
    }
    let open_one = || {
        let is_held = |feed: &&Held| !feed.gate.is_closed() && !world.asked(&feed.feed).is_empty();
        feeds.iter().find(is_held).expect("one was asked").open();
    };
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    // Each that ends makes room for one more.
    for asked in 6..=14 {
        until(|| world.times().len() == asked).await;
        assert_eq!(world.waiting.now(), 6);
        if asked < 14 {
            open_one();
        }
    }
    feeds.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    assert_eq!((world.times().len(), world.waiting.most()), (14, 6));
    assert_eq!(world.titles().len(), 14);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panic_stops_no_other_feed() {
    for reads_panics in [false, true] {
        let mut world = World::new();
        let bad = [world.feed(rss(&["Bad"]), 0).await];
        let good = world.feed(rss(&["Good"]), 0).await;
        world.follow_working(&bad[0]);
        world.follow_working(&good);
        let source = Test {
            panics: !reads_panics,
            reads_panics,
            ..Test::of(&bad)
        };
        // A panic in the task of the test would end the test.
        let refresh = spawn(&world.refresher(vec![source]), Which::All);
        assert!(refresh.await.expect("the refresh goes on"));
        assert_eq!(world.titles(), ["Good"]);
    }
}

/// Each answer can be large.
#[tokio::test(flavor = "multi_thread")]
async fn six_answers_are_read_at_once() {
    let mut world = World::new();
    let mut feeds = vec![];
    for _ in 0..14 {
        let feed = world.feed(rss(&["One"]), 0).await;
        world.follow_working(&feed);
        feeds.push(feed);
    }
    let reading = Arc::new(Semaphore::new(0));
    let source = Test {
        reading: Some(reading.clone()),
        ..Test::of(&feeds)
    };
    let refresh = spawn(&world.refresher(vec![source]), Which::Due);
    until(|| world.times().len() >= 6).await;
    sleep(Duration::from_millis(200)).await;
    let asked = world.times().len();
    // Before the check, or a failure would wait for the readers for good.
    reading.close();
    assert_eq!(asked, 6);
    assert!(refresh.await.unwrap());
    assert_eq!(world.titles().len(), 14);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_when_nothing_is_due() {
    let mut world = World::new();
    let feed = world.feed(rss(&["One"]), 0).await;
    let id = world.follow(&feed);
    let refresher = world.refresher(vec![]);
    assert!(run(&refresher, Which::Due).await);
    assert!(!run(&refresher, Which::Due).await);
    assert_eq!((world.asked(&feed).len(), due_in(&world.t, id)), (1, 30));
}

/// Three feeds that are not due are asked, to tell a dead feed from a computer that is offline.
#[tokio::test(flavor = "multi_thread")]
async fn being_offline_is_no_failure_of_a_feed() {
    for is_offline in [true, false] {
        let mut world = World::new();
        let dead = world.server(|_| broken()).await;
        let dead = [
            world.follow_working(&dead),
            world.follow(&dead.join("/2").unwrap()),
        ];
        let mut others = vec![];
        for _ in 0..5 {
            let answer = move |_: &str| if is_offline { broken() } else { ok(&rss(&[])) };
            let feed = world.server(answer).await;
            let id = world.follow_working(&feed);
            change(&world.t, id, |state| {
                state.next_at = Some(Timestamp::now() + minutes(20))
            });
            others.push(feed);
        }
        run(&world.refresher(vec![]), Which::Due).await;
        let asked: usize = others.iter().map(|feed| world.asked(feed).len()).sum();
        assert_eq!(asked, 3);
        // The first one worked before, and gets one early try: the network may just have come back.
        let expected = match is_offline {
            true => [(0, 5), (0, 5)],
            false => [(1, 5), (1, 30)],
        };
        for (feed, expected) in dead.into_iter().zip(expected) {
            let state = world.state(feed);
            assert_eq!((state.failures, due_in(&world.t, feed)), expected);
            assert_eq!(state.last_error, Some(FeedError::Network));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_that_a_server_asked_for_holds_on_request() {
    let mut world = World::new();
    let busy = world
        .server(|_| status(429).insert_header("retry-after", "3600"))
        .await;
    let id = world.follow_working(&busy);
    let refresher = world.refresher(vec![]);
    for _ in 0..3 {
        run(&refresher, Which::All).await;
    }
    assert_eq!(refresher.subscribe(&busy, None).await.unwrap(), id);
    assert_eq!((world.asked(&busy).len(), due_in(&world.t, id)), (1, 60));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_refreshes_never_run_at_once() {
    let mut world = World::new();
    let feed = world.held_feed("One").await;
    world.follow_working(&feed.feed);
    let refresher = world.refresher(vec![]);
    let all = || run(&refresher, Which::All);
    let mut four = Box::pin(async { tokio::join!(all(), all(), all(), all()) });
    tokio::select! {
        _ = &mut four => panic!("the answer is held"),
        () = until(|| world.waiting.now() == 1) => {}
    }
    // The others have asked for their turn by now.
    assert!(waits(&mut four).await);
    feed.open();
    four.await;
    // The first one asks. The others waited for it, and one of them may have come too late.
    let count = world.times().len();
    assert!((1..=2).contains(&count), "{count}");
    assert_eq!(world.waiting.most(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_day_on_which_a_refresh_began_is_closed() {
    let mut world = World::new();
    let feed = world.feed(posts(&[60, 120]), 0).await;
    let id = world.follow_working(&feed);
    world.store.set_feed_important(id, true).unwrap();
    let days = AtomicUsize::new(0);
    // Any later moment is on another day.
    let day = |_| match days.fetch_add(1, Ordering::SeqCst) {
        0 => TODAY,
        _ => date(2026, 12, 28),
    };
    let refresher = world.refresher(vec![]);
    refresher
        .refresh(Which::Due, |_| TODAY, || ())
        .await
        .unwrap();
    // An empty set is not closed, and Home fills it.
    let home = world.store.home(Timestamp::now(), TODAY, None).unwrap();
    assert_eq!(home.priority.len(), 2);
    refresher.refresh(Which::All, day, || ()).await.unwrap();
    assert_eq!(closed_days(&world), [TODAY.to_string()]);
}

/// Otherwise Priority would keep what is old, seconds before the new articles come. Somebody who is
/// offline all day still has a list from what is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_without_a_network_leaves_the_day_open() {
    let mut world = World::new();
    let is_online = Arc::new(AtomicBool::new(false));
    let online = is_online.clone();
    let answer = move |_: &str| match online.load(Ordering::SeqCst) {
        true => ok(&rss(&["New"])),
        false => broken(),
    };
    let link = world.server(answer).await;
    let feed = world.follow_working(&link);
    open_home(&world, feed);
    let refresher = world.refresher(vec![]);
    // The second time nothing is due, but the feed still waits for the network.
    for is_any in [true, false] {
        assert_eq!(run(&refresher, Which::Due).await, is_any);
        assert!(closed_days(&world).is_empty(), "{is_any}");
        assert_eq!(picks(&world).len(), 1);
    }
    run(&refresher, Which::All).await;
    assert!(refresher.was_offline());
    is_online.store(true, Ordering::SeqCst);
    run(&refresher, Which::All).await;
    assert!(!refresher.was_offline());
    assert_eq!(closed_days(&world), [TODAY.to_string()]);
    assert_eq!(picks(&world).len(), 2);
}

/// The day stays open then, but nobody gets more than the 10 picks.
#[tokio::test(flavor = "multi_thread")]
async fn a_day_without_a_network_has_one_set() {
    let mut world = World::new();
    let link = world.server(|_| broken()).await;
    let feed = world.follow_working(&link);
    world.store.set_feed_important(feed, true).unwrap();
    for n in 0..15 {
        world.t.created(item(feed, &n.to_string()));
    }
    let refresher = world.refresher(vec![]);
    let first = picks(&world);
    assert_eq!(first.len(), 10);
    for done in 0..10 {
        world.store.hasten_offline().unwrap();
        run(&refresher, Which::Due).await;
        assert_eq!(picks(&world), first[done..]);
        world.store.set_done(first[done], true).unwrap();
    }
    assert!(picks(&world).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_finds_nothing_due_closes_the_day() {
    let mut world = World::new();
    let link = world.feed(rss(&["One"]), 0).await;
    let feed = world.follow_working(&link);
    plan(&world, feed, 20);
    open_home(&world, feed);
    assert!(!run(&world.refresher(vec![]), Which::Due).await);
    assert_eq!(closed_days(&world).len(), 1);
}

/// Only the end of the refresh knows then that there is a network.
#[tokio::test(flavor = "multi_thread")]
async fn the_day_closes_when_only_a_probe_finds_the_network() {
    let mut world = World::new();
    let dead = world.server(|_| broken()).await;
    world.follow_working(&dead);
    let healthy = world.feed(rss(&["New"]), 0).await;
    let feed = world.follow_working(&healthy);
    plan(&world, feed, 20);
    open_home(&world, feed);
    let refresher = world.refresher(vec![]);
    run(&refresher, Which::Due).await;
    assert_eq!(world.asked(&healthy).len(), 1, "as a probe");
    assert!(!refresher.was_offline());
    assert_eq!(closed_days(&world), [TODAY.to_string()]);
}

/// Picks an article of this feed for today. Without one there is no day to close.
fn open_home(world: &World, feed: Uuid) {
    world.store.set_feed_important(feed, true).unwrap();
    world.t.created(item(feed, "Old"));
    let home = world.store.home(Timestamp::now(), TODAY, None).unwrap();
    assert_eq!(home.priority.len(), 1);
}

/// Priority, as the screen shows it.
fn picks(world: &World) -> Vec<Uuid> {
    let home = world.store.home(Timestamp::now(), TODAY, None).unwrap();
    home.priority.iter().map(|card| card.id).collect()
}

fn closed_days(world: &World) -> Vec<String> {
    let conn = world.t.sql();
    let mut statement = conn.prepare("SELECT day FROM closed_day").unwrap();
    let days = statement.query_map([], |row| row.get(0)).unwrap();
    days.map(Result::unwrap).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn new_articles_are_told_before_a_slow_feed_ends() {
    let mut world = World::new();
    for _ in 0..2 {
        let feed = world.feed(rss(&["New"]), 0).await;
        world.follow_working(&feed);
    }
    let slow = world.held_feed("New").await;
    world.follow_working(&slow.feed);
    let told = Mutex::new(Vec::new());
    let pause = Duration::from_millis(500);
    let refresher = world.new_refresher(vec![]).telling_every(pause);
    let start = Instant::now();
    let news = || {
        let saved = world.titles().len();
        told.lock().unwrap().push((start.elapsed(), saved));
    };
    let mut refresh = Box::pin(refresher.refresh(Which::Due, |_| TODAY, news));
    tokio::select! {
        _ = &mut refresh => panic!("the answer is held"),
        () = until(|| world.titles().len() == 2 && !told.lock().unwrap().is_empty()) => {}
    }
    slow.open();
    refresh.await.unwrap();
    assert_eq!(world.titles().len(), 3);
    // Not for each feed, and not for what came last: the caller tells that.
    let told = told.into_inner().unwrap();
    let mut before = (Duration::ZERO, 0);
    for (at, saved) in &told {
        assert!(*at - before.0 >= pause, "{told:?}");
        assert!(*saved > before.1 && *saved < 3, "{told:?}");
        before = (*at, *saved);
    }
}

/// The restart of an update waits this way, also while a long refresh has many feeds to go.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_takes_the_feeds_that_are_asked_and_keeps_others_from_starting() {
    let mut world = World::new();
    let feeds = follow_dead(&mut world, 30).await;
    let refresher = world.refresher(vec![]);
    let refresh = spawn(&refresher, Which::Due);
    until(|| world.waiting.now() == 6).await;
    // It asks for its turn while the first six are held.
    let mut turn = Box::pin(refresher.wait());
    assert!(waits(&mut turn).await);
    let open_asked = || {
        let asked = feeds
            .iter()
            .filter(|held| !world.asked(&held.feed).is_empty());
        asked.for_each(Held::open);
    };
    let turn = tokio::select! {
        turn = &mut turn => turn,
        () = until(|| { open_asked(); false }) => unreachable!("it ends in a panic"),
    };
    let asked = || {
        let feeds = world.store.feeds().unwrap().into_iter();
        feeds
            .filter(|feed| world.state(feed.id).failures > 0)
            .count()
    };
    assert_eq!((asked(), world.times().len()), (6, 6));
    sleep(Duration::from_millis(200)).await;
    assert_eq!((asked(), world.times().len()), (6, 6));
    assert!(!refresh.is_finished() && refresher.try_start().is_none());
    drop(turn);
    feeds.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    assert_eq!(asked(), 0, "none answered, so this computer is offline");
    // Those that left the line for it, too.
    assert!(feeds.iter().all(|held| world.asked(&held.feed).len() == 1));
}

/// The restart of an update keeps its turn for good, and a refresh that is through must still end.
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_ends_while_another_waits_for_its_turn() {
    let mut world = World::new();
    let feed = world.held_feed("One").await;
    world.follow_working(&feed.feed);
    let refresher = world.refresher(vec![]);
    let refresh = spawn(&refresher, Which::All);
    until(|| world.waiting.now() == 1).await;
    let mut turn = Box::pin(refresher.wait());
    assert!(waits(&mut turn).await);
    feed.open();
    let _turn = turn.await;
    let ended = timeout(NEVER, refresh).await;
    assert!(ended.expect("it ends").unwrap());
}

async fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < NEVER, "it never happens");
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_feeds_of_a_source_with_a_gap_are_asked_one_by_one() {
    let mut world = World::new();
    let slow = world.held_feeds(7, "Slow").await;
    for held in &slow[..6] {
        world.follow_working(&held.feed);
    }
    let others = world.held_feeds(6, "Quick").await;
    for held in &others {
        world.follow_working(&held.feed);
    }
    let slow_links: Vec<_> = slow.iter().map(|held| held.feed.clone()).collect();
    let source = Test {
        gap: Duration::from_millis(300),
        ..Test::of(&slow_links)
    };
    let refresher = world.refresher(vec![source]);
    let refresh = spawn(&refresher, Which::Due);
    let link = slow_links[6].clone();
    let added = tokio::spawn(async move { refresher.subscribe(&link, None).await });
    let asked = |feeds: &[Held]| -> usize {
        let counts = feeds.iter().map(|held| world.asked(&held.feed).len());
        counts.sum()
    };
    // Those that wait for the source hold no place, so all others run beside the one that is asked.
    until(|| asked(&slow) == 1 && asked(&others) >= 5).await;
    others.iter().for_each(Held::open);
    until(|| asked(&others) == 6).await;
    assert_eq!(asked(&slow), 1, "the first one is still held");
    slow.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    added.await.unwrap().unwrap();
    let mut times: Vec<_> = slow_links
        .iter()
        .flat_map(|feed| world.asked(feed))
        .collect();
    times.sort();
    assert_eq!(times.len(), 7);
    for pair in times.windows(2) {
        assert!(pair[1].duration_since(pair[0]) >= Duration::from_millis(300));
    }
    let most = slow.iter().map(|held| held.waiting.most());
    assert_eq!(most.max(), Some(1));
}

fn points(world: &World) -> Vec<Option<u32>> {
    let latest = world.t.store.latest(10).unwrap().into_iter();
    let articles = latest.map(|card| world.t.store.article(card.id).unwrap().unwrap());
    articles.map(|article| article.sources[0].points).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_further_answers_of_a_source_are_used() {
    let mut world = World::new();
    let feed = [world.feed(rss(&["One", "Two"]), 0).await];
    let api = world.server(|_| status(200).set_body_string("2")).await;
    let source = Test {
        // Only the first is asked.
        more: vec![api.clone(); 3],
        ..Test::of(&feed)
    };
    let refresher = world.refresher(vec![source]);
    refresher.subscribe(&feed[0], None).await.unwrap();
    assert_eq!(world.asked(&api).len(), 1);
    assert_eq!(points(&world), [Some(2), Some(2)]);
}

/// Such as Hacker News, whose points are at another host.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_did_not_change_asks_for_nothing_further() {
    let mut world = World::new();
    // What the feed and the other host answer now.
    let state = Arc::new(Mutex::new((200, "7")));
    let now = state.clone();
    let feed = world.server(move |_| match now.lock().unwrap().0 {
        200 => ok(&rss(&["One"])),
        code => status(code),
    });
    let feed = [feed.await];
    let now = state.clone();
    let api = world.server(move |_| status(200).set_body_string(now.lock().unwrap().1));
    let api = api.await;
    let source = Test {
        more: vec![api.clone()],
        ..Test::of(&feed)
    };
    world.follow_working(&feed[0]);
    let refresher = world.refresher(vec![source]);
    for (answers, asked, known) in [((200, "7"), 1, 7), ((304, "8"), 1, 7), ((200, "8"), 2, 8)] {
        *state.lock().unwrap() = answers;
        run(&refresher, Which::All).await;
        assert_eq!(world.asked(&api).len(), asked, "{answers:?}");
        assert_eq!(points(&world), [Some(known)], "{answers:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_further_answers_the_items_are_saved() {
    for case in ["missing", "silent", "hostile", "private", "panic"] {
        let mut world = World::new();
        if case == "silent" {
            world.limit = Some(Duration::from_secs(2));
        }
        let feed = [world.feed(rss(&["One"]), 0).await];
        let more = match case {
            "missing" => world.server(|_| status(404)).await,
            "silent" => world.held("", |_| vec![]).await.feed,
            // The source panics on it.
            "hostile" => world.server(|_| status(200).set_body_string("x")).await,
            _ => url("http://192.168.0.1/"),
        };
        let source = Test {
            more: vec![more.clone(); 30],
            more_panics: case == "panic",
            ..Test::of(&feed)
        };
        let refresher = world.refresher(vec![source]);
        // A panic in the task of the test would end the test.
        let link = feed[0].clone();
        let added = tokio::spawn(async move { refresher.subscribe(&link, None).await });
        let id = added.await.expect(case);
        assert_eq!(world.titles(), ["One"], "{case}");
        assert_eq!(world.state(id.unwrap()).last_error, None);
        // A server that is silent is not asked again.
        if case == "silent" {
            assert_eq!(world.asked(&more).len(), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_leads_to_the_feed_of_a_link() {
    let mut world = World::new();
    let feed = world.feed(rss(&["Right"]), 0).await;
    let named = feed.to_string();
    let site = world
        .server(move |path| match path {
            "/ask" => status(200).set_body_string(named.clone()),
            _ => ok(&rss(&["Wrong"])),
        })
        .await;
    let link = site.join("/profile").unwrap();
    for source in [
        Test {
            leads_to: Some(feed.clone()),
            ..Test::of(&[])
        },
        Test {
            asks: Some(site.join("/ask").unwrap()),
            ..Test::of(&[])
        },
    ] {
        let id = world.refresher(vec![source]).subscribe(&link, None).await;
        assert_eq!(address(&world.t, id.unwrap()), feed.as_str());
        assert_eq!(world.titles(), ["Right"]);
    }
}

/// Such as `youtube.com/@name`, which looks like a profile of Mastodon.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_a_source_took_by_mistake_is_an_ordinary_one() {
    let mut world = World::new();
    let site = world
        .server(|path| match path {
            "/profile" => ok("<link rel=alternate type='application/rss+xml' href='/real'>"),
            "/real" => ok(&rss(&["Real"])),
            "/page" => ok("<p>No feed"),
            "/text" => status(200).set_body_string("not an address"),
            "/busy" => status(503),
            _ => status(404),
        })
        .await;
    let at = |path: &str| site.join(path).unwrap();
    for (leads_to, asks) in [
        (Some("/none"), None),
        (Some("/page"), None),
        (None, Some("/none")),
        (None, Some("/text")),
    ] {
        let source = Test {
            leads_to: leads_to.map(at),
            asks: asks.map(at),
            ..Test::of(&[])
        };
        let id = world
            .refresher(vec![source])
            .subscribe(&at("/profile"), None)
            .await;
        assert_eq!(address(&world.t, id.unwrap()), at("/real").as_str());
    }
    // A site that has a problem now may well be the right one.
    let source = Test {
        leads_to: Some(at("/busy")),
        ..Test::of(&[])
    };
    let failed = world
        .refresher(vec![source])
        .subscribe(&at("/profile"), None)
        .await;
    let is_status = matches!(failed, Err(PipelineError::Fetch(FetchError::Status(503))));
    assert!(is_status, "{failed:?}");
}

#[test]
fn a_feed_of_youtube_is_an_ordinary_feed() {
    let sources = Sources::built_in();
    let feed = url("https://www.youtube.com/feeds/videos.xml?channel_id=UC1");
    assert_eq!(sources.of(&feed).id(), "feed");
    assert!(matches!(sources.resolve(&feed), Some((_, Resolution::Feed(link))) if link == feed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_host_is_open_only_to_the_feed_that_may_reach_it() {
    let mut world = World::new();
    let private = world.feed(rss(&["Private"]), 0).await;
    let second = world.feed(rss(&["Second"]), 0).await;
    let to_private = private.to_string();
    let public = world.server(move |_| redirect(&to_private)).await;
    let (to_public, to_second) = (public.clone(), second.to_string());
    let twisted = world.server(move |_| redirect(&to_second)).await;
    // Only this one counts as public.
    world
        .ports
        .retain(|(_, port)| Some(*port) == to_public.port());
    let refresher = world.refresher(vec![]);
    let place = |link: &Url| Some(("127.0.0.1".to_owned(), link.port().unwrap()));
    let blocked = |result: Result<Uuid, PipelineError>| {
        let is_blocked = matches!(
            result,
            Err(PipelineError::Fetch(FetchError::BlockedAddress))
        );
        assert!(is_blocked, "{result:?}");
    };
    blocked(refresher.subscribe(&private, None).await);
    blocked(refresher.subscribe(&private, place(&second)).await);
    blocked(refresher.subscribe(&public, None).await);
    // The user allows the host of the link itself, and not what a public one leads to.
    blocked(refresher.subscribe(&public, place(&private)).await);
    blocked(refresher.subscribe(&twisted, place(&twisted)).await);
    assert!(world.t.store.feeds().unwrap().is_empty());

    let id = refresher
        .subscribe(&private, place(&private))
        .await
        .unwrap();
    assert_eq!(
        world.t.store.feed_options(id).unwrap().allowed_host,
        place(&private)
    );
    let other = world.follow(&public);
    run(&refresher, Which::All).await;
    assert_eq!(world.state(id).last_error, None);
    assert_eq!(
        world.state(other).last_error,
        Some(FeedError::BlockedAddress)
    );
    assert_eq!(world.titles(), ["Private"]);
}

/// A page on the home network may name a feed anywhere. That one gets no permission.
#[tokio::test(flavor = "multi_thread")]
async fn a_permission_is_not_passed_on_to_the_feed_of_another_host() {
    let mut world = World::new();
    let feed = world.feed(rss(&["Outside"]), 0).await;
    let public = world.ports.clone();
    let name = format!("<link rel=alternate type='application/rss+xml' href='{feed}'>");
    let page = world.server(move |_| ok(&name)).await;
    world.ports = public;
    let allowed = Some(("127.0.0.1".to_owned(), page.port().unwrap()));
    let id = world
        .refresher(vec![])
        .subscribe(&page, allowed)
        .await
        .unwrap();
    assert_eq!(address(&world.t, id), feed.as_str());
    assert_eq!(world.t.store.feed_options(id).unwrap().allowed_host, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_is_checked_as_often_as_it_posts() {
    let every = |gap: i64| (1..=12).map(|n| n * gap).collect::<Vec<_>>();
    let week = 7 * 24 * 60;
    let future = [vec![-10, -20, -30, -40], every(120)].concat();
    for (ago, expected) in [
        (every(120), 30),
        (every(10), 15),
        (every(week), 24 * 60),
        (every(480), 120),
        (vec![], 30),
        (vec![480, 960], 30),
        (vec![480, 960, 1440], 120),
        (future, 30),
        // One long break, and several posts at once, say nothing about the usual gap.
        ([every(480), vec![100_000, 100_480]].concat(), 120),
        (vec![480, 480, 480, 480, 960, 960, 1440, 1920], 120),
    ] {
        let mut world = World::new();
        let feed = world.feed(posts(&ago), 0).await;
        let id = world.follow(&feed);
        run(&world.refresher(vec![]), Which::Due).await;
        assert_eq!(due_in(&world.t, id), expected, "{ago:?}");
        assert_eq!(
            world.t.info(id).checked_every.as_secs(),
            expected as u64 * 60
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_feed_keeps_its_interval() {
    let mut world = World::new();
    let feed = world.server(|_| status(304)).await;
    let id = world.follow(&feed);
    change(&world.t, id, |state| {
        state.interval = Some(Duration::from_mins(200))
    });
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(due_in(&world.t, id), 200);
    assert_eq!(world.state(id).interval, Some(Duration::from_mins(200)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_choice_of_a_feed_comes_before_that_of_the_app() {
    let mut world = World::new();
    let xml = posts(&[480, 960, 1440, 1920]);
    let feed = world.feed(xml, 0).await;
    choose_for_all(&world.t, Interval::H24);
    let id = world.follow(&feed);
    let refresher = world.refresher(vec![]);
    for (choice, expected) in [
        (Some(Interval::H1), 60),
        (Some(Interval::Automatic), 120),
        (None, 24 * 60),
    ] {
        world.t.store.set_feed_interval(id, choice).unwrap();
        run(&refresher, Which::All).await;
        assert_eq!(due_in(&world.t, id), expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_and_the_wait_after_a_failure_win_over_any_choice() {
    let mut world = World::new();
    let paused = world
        .server(|_| ok(&rss(&["One"])).insert_header("retry-after", "7200"))
        .await;
    let failing = world.server(|_| status(500)).await;
    choose_for_all(&world.t, Interval::M15);
    let (paused, failing) = (world.follow(&paused), world.follow(&failing));
    let refresher = world.refresher(vec![]);
    run(&refresher, Which::Due).await;
    assert_eq!(
        (due_in(&world.t, paused), due_in(&world.t, failing)),
        (120, 30)
    );
    run(&refresher, Which::All).await;
    assert_eq!(
        (due_in(&world.t, paused), due_in(&world.t, failing)),
        (120, 60)
    );
    assert_eq!(world.times().len(), 3);
    let info = world.t.info(paused);
    assert_eq!(info.checked_every, Duration::from_mins(15));
    assert!(info.paused_until.unwrap() > Timestamp::now() + minutes(119));
    assert_eq!(world.t.info(failing).checked_every, Duration::from_mins(15));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_from_an_import_takes_its_title_once() {
    let mut world = World::new();
    let count = AtomicUsize::new(0);
    let feed = world
        .server(move |_| {
            let title = format!("Title {}", count.fetch_add(1, Ordering::SeqCst));
            ok(&rss(&["One"])
                .replace("Pier", &title)
                .replace("pier", "site"))
        })
        .await;
    let id = world.t.store.add_feed(&feed, "", None).unwrap();
    world.t.store.set_feed_name(id, Some("Mine")).unwrap();
    // What the search would read when the first article arrives.
    let trigger = "CREATE TABLE seen (title TEXT);
        CREATE TRIGGER first AFTER INSERT ON item BEGIN
            INSERT INTO seen SELECT title FROM feed WHERE id = NEW.feed_id;
        END";
    world.t.sql().execute_batch(trigger).unwrap();
    let refresher = world.refresher(vec![]);
    for _ in 0..2 {
        run(&refresher, Which::All).await;
        let info = world.t.info(id);
        assert_eq!((&*info.title, &*info.own_title), ("Mine", "Title 0"));
        assert_eq!(info.site, Some(url("https://site.example/")));
    }
    let seen = world
        .t
        .sql()
        .query_row("SELECT title FROM seen", [], |row| row.get(0));
    assert_eq!(seen, Ok("Title 0".to_owned()));
}

/// An import with many addresses that do not answer until the test lets them hang up.
#[tokio::test(flavor = "multi_thread")]
async fn dead_feeds_hold_back_neither_the_others_nor_the_user() {
    let mut world = World::new();
    // No request ends by itself.
    world.limit = Some(Duration::from_mins(10));
    let (mut dead, mut working) = (vec![], vec![]);
    for _ in 0..100 {
        let server = world.held("", |_| vec![]).await;
        let id = world.follow(&server.feed);
        dead.push((server, id));
    }
    // As many as stand in line at once.
    for _ in 0..50 {
        let feed = world.feed(rss(&["New"]), 0).await;
        let id = world.follow_working(&feed);
        working.push((feed, id));
    }
    open_home(&world, working[0].1);

    let refresher = world.refresher(vec![]);
    let asked = || -> usize {
        let times = working.iter().map(|(feed, _)| world.asked(feed).len());
        times.sum()
    };
    let failures = || -> Vec<u32> {
        let failures = dead.iter().map(|(_, id)| world.state(*id).failures);
        failures.filter(|failures| *failures > 0).collect()
    };
    let held = || -> Vec<&Held> {
        let held = dead.iter().map(|(server, _)| server);
        held.filter(|server| !world.asked(&server.feed).is_empty())
            .collect()
    };
    let first = spawn(&refresher, Which::Due);
    // Six are asked at once, and only after all that work.
    until(|| held().len() == 6).await;
    assert_eq!((asked(), failures().len()), (50, 0));
    until(|| closed_days(&world).len() == 1).await;

    // While six dead feeds are asked, the user asks. That counts from the first look at the future,
    // before those feeds end.
    let clicked = refresher.clone();
    let mut second = Box::pin(async move { run(&clicked, Which::All).await });
    assert!(waits(&mut second).await);
    let second = tokio::spawn(second);
    // Those six end, and what comes after them stays held.
    held().into_iter().for_each(Held::open);
    until(|| asked() == 100).await;
    assert_eq!(
        failures().len(),
        6,
        "those that stood in line were not asked"
    );
    for (server, _) in &dead {
        server.open();
    }
    for refresh in [first, second] {
        assert!(refresh.await.unwrap());
    }
    // The first six are asked again, because the user asked after that.
    let failures = failures();
    assert_eq!((failures.len(), failures.iter().sum::<u32>()), (100, 106));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_host_is_asked_twice_at_a_time_and_holds_nobody_back() {
    let mut world = World::new();
    world.limit = Some(Duration::from_mins(10));
    let page = "<article><p>".to_owned() + &"The keepers climbed the stairs. ".repeat(40);
    let slow = world
        .held("/image", move |path| match path {
            "/page" => answer("text/html", page.as_bytes()),
            "/number" => answer("text/plain", b"1"),
            "/image" => answer("image/png", PNG),
            _ => answer("application/rss+xml", rss(&["One"]).as_bytes()),
        })
        .await;
    for n in 0..20 {
        world.follow_working(&slow.feed.join(&format!("/feed/{n}")).unwrap());
    }
    let mut others = vec![];
    for _ in 0..5 {
        let feed = world.feed(rss(&["Quick"]), 0).await;
        world.follow_working(&feed);
        others.push(feed);
    }
    // An article whose page is on the slow host.
    let mut entry = item(world.follow(&others[0]), "Excerpt");
    entry.link = Some(slow.feed.join("/page").unwrap());
    entry.is_excerpt = true;
    let article = world.t.created(entry);
    let source = Test {
        more: vec![slow.feed.join("/number").unwrap()],
        ..Test::of(std::slice::from_ref(&slow.feed))
    };
    let refresher = world.refresher(vec![source]);
    let fetcher = world.fetcher();
    let folder = world.t.folder.join("images");
    let images = Images::new(folder, world.store.clone(), fetcher.clone());
    let port = slow.feed.port().unwrap().to_string();
    // What the slow host was asked for, in that order.
    let paths = || -> Vec<String> {
        let log = world.log.lock().unwrap();
        let paths = log.iter().filter_map(|(_, path)| path.strip_prefix(&port));
        paths.map(str::to_owned).collect()
    };
    let refresh = spawn(&refresher, Which::Due);
    // All of this happens while the slow host answers nothing but images.
    until(|| world.asked(&slow.feed).len() == 2).await;
    until(|| others.iter().all(|feed| !world.asked(feed).is_empty())).await;
    let image = slow.feed.join("/image").unwrap();
    let picture = images.get(article, &image);
    let image = timeout(NEVER, picture).await;
    assert!(image.expect("images wait for nobody").is_ok());
    // The page stands in the queue from the first look at the future.
    let mut load = Box::pin(load_full(article, &fetcher, &world.pace, &world.store));
    assert!(waits(&mut load).await);
    // Only one turn is free now, so only one request can come, and nothing can overtake it.
    slow.answer_one();
    tokio::select! {
        loaded = &mut load => panic!("its answer is held: {loaded:?}"),
        () = until(|| paths().len() == 4) => {}
    }
    assert_eq!(paths().last().unwrap(), "/page", "it goes before the feeds");
    slow.open();
    load.await.unwrap();
    assert!(refresh.await.unwrap());

    assert_eq!(slow.waiting.most(), 2);
    let paths: Vec<_> = paths()
        .into_iter()
        .filter(|path| path != "/image")
        .collect();
    assert_eq!(paths.len(), 41);
    // At most two are under way: what they ask next comes before one more.
    let mut under_way = 0;
    for path in paths.iter().filter(|path| *path != "/page") {
        under_way += if path.starts_with("/feed") { 1 } else { -1 };
        assert!((0..=2).contains(&under_way), "{paths:?}");
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x14\0\0\0\x0a\x08\x06\0\0\0";

/// The wait for a turn is not part of the time limit of a request.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_has_its_whole_time_after_its_turn() {
    let mut world = World::new();
    let limit = Duration::from_secs(1);
    world.limit = Some(limit);
    let host = world.server(|_| ok(&rss(&["One"]))).await;
    let feeds = [0, 1].map(|n| world.follow_working(&host.join(&format!("/{n}")).unwrap()));
    // The host has no turn left for longer than the limit.
    let held = (
        world.pace.turn(&host, None).await,
        world.pace.turn(&host, None).await,
    );
    let mut refresh = Box::pin(run_due(&world));
    assert!(timeout(limit + limit / 10, &mut refresh).await.is_err());
    assert_eq!(world.asked(&host).len(), 0);
    drop(held);
    assert!(refresh.await);
    assert_eq!(world.asked(&host).len(), 2);
    assert_eq!(feeds.map(|feed| world.state(feed).last_error), [None, None]);
}

async fn run_due(world: &World) -> bool {
    run(&world.refresher(vec![]), Which::Due).await
}

/// Without this, a host that never answers would keep its turns for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_gets_no_answer_ends_and_lets_the_next_one_start() {
    let mut world = World::new();
    world.limit = Some(Duration::from_millis(500));
    let silent = world.held("", |_| vec![]).await;
    for n in 0..4 {
        world.follow(&silent.feed.join(&format!("/{n}")).unwrap());
    }
    assert!(timeout(NEVER, run_due(&world)).await.expect("it ends"));
    assert_eq!(world.asked(&silent.feed).len(), 4);
}

/// After an import, the icon of its site may be there before the feed was read.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_podcast_gets_its_cover_at_once() {
    for (sound, is_due) in [
        (
            r#"<enclosure url="https://a.example/1.mp3" type="audio/mpeg"/>"#,
            true,
        ),
        ("", false),
    ] {
        let mut world = World::new();
        let site = world
            .server(move |_| {
                let image = "<image><url>https://a.example/cover.png</url></image><item>";
                let feed = rss(&["One"]).replacen("<item>", &format!("{image}{sound}"), 1);
                ok(&feed)
            })
            .await;
        let feed = world.follow_working(&site);
        let known = url("https://pier.example/");
        world.store.add_feed(&site, "Pier", Some(&known)).unwrap();
        let sql = "INSERT INTO feed_icon (feed_id, file, next_at)
            VALUES (?1, zeroblob(32), '2090-01-01T00:00:00.000000000Z')";
        world.t.sql().execute(sql, [feed.as_bytes()]).unwrap();
        run(&world.refresher(vec![]), Which::All).await;
        let sql = "SELECT next_at IS NULL FROM feed_icon WHERE offered IS NOT NULL";
        let due: bool = world.t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
        assert_eq!(due, is_due);
    }
}

/// Also of a feed that names none any more. Its icon is looked for later, from this address.
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_keeps_the_picture_that_the_feed_names() {
    let mut world = World::new();
    let asked = AtomicUsize::new(0);
    let site = world
        .server(move |_| {
            let image = match asked.fetch_add(1, Ordering::SeqCst) {
                0 => "<image><url>https://a.example/cover.png</url></image>",
                _ => "",
            };
            ok(&rss(&["One"]).replacen("<item>", &format!("{image}<item>"), 1))
        })
        .await;
    world.follow_working(&site);
    let refresher = world.refresher(vec![]);
    for expected in [Some("https://a.example/cover.png"), None] {
        run(&refresher, Which::All).await;
        let sql = "SELECT offered FROM feed_icon";
        let offered: Option<String> = world.t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
        assert_eq!(offered.as_deref(), expected);
    }
}

// Addresses that a site changes

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_the_other_spelling_settles_the_address() {
    for old_first in [true, false] {
        let mut world = World::new();
        let site = world
            .server(|path| match path {
                "/feed" => redirect("/feed/"),
                _ => ok(&rss(&["One"])).insert_header("etag", "\"1\""),
            })
            .await;
        let new = site.join("/feed/").unwrap();
        let refresher = world.refresher(vec![]);
        // One alone takes the address, and its state goes with it.
        let old = world.follow_working(&site);
        run(&refresher, Which::Due).await;
        assert_eq!(address(&world.t, old), new.as_str());
        assert_eq!(world.state(old).etag.as_deref(), Some("\"1\""));

        // One that is there gets what the other has.
        let second = world.follow(&site);
        assert_ne!(second, old);
        world.store.set_feed_important(second, true).unwrap();
        world.store.set_feed_name(second, Some("Mine")).unwrap();
        for id in if old_first {
            [second, old]
        } else {
            [old, second]
        } {
            for feed in [second, old] {
                let wait = if feed == id { -1 } else { 60 };
                let next = Some(Timestamp::now() + minutes(wait));
                change(&world.t, feed, |state| state.next_at = next);
            }
            run(&refresher, Which::Due).await;
        }
        assert_eq!(followed(&world.t), [old]);
        let info = world.t.info(old);
        assert_eq!((&*info.title, info.important), ("Mine", true));
        assert_eq!(world.titles(), ["One"]);
        assert_eq!(info.last_error, None);

        // Pasting the other spelling again gives the feed that is there.
        assert_eq!(refresher.subscribe(&site, None).await.unwrap(), old);
        assert_eq!(followed(&world.t), [old]);
    }
}

// What a long or hindered refresh must not do

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_host_does_not_starve_a_new_feed() {
    let mut world = World::new();
    world.limit = Some(Duration::from_mins(10));
    let slow = world.held_feed("Slow").await;
    let mut ids = vec![];
    for n in 0..32 {
        ids.push(world.follow_working(&slow.feed.join(&format!("/{n}")).unwrap()));
    }
    open_home(&world, ids[0]);
    let new = world.feed(rss(&["New"]), 0).await;
    world.follow(&new);
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| world.titles().contains(&"New".to_owned())).await;
    assert!(world.asked(&slow.feed).len() <= 2);
    assert!(
        closed_days(&world).is_empty(),
        "those that work are not through"
    );
    slow.open();
    assert!(refresh.await.unwrap());
    assert_eq!(world.asked(&slow.feed).len(), 32);
    assert_eq!(closed_days(&world).len(), 1);
}

/// Somebody with many feeds imports one more.
#[tokio::test(flavor = "multi_thread")]
async fn at_most_250_feeds_that_work_go_before_a_new_one() {
    let mut world = World::new();
    // On many hosts, so that the line is full.
    let mut hosts = vec![];
    for _ in 0..25 {
        let host = world.feed(rss(&["Old"]), 0).await;
        for n in 0..16 {
            world.follow_working(&host.join(&format!("/{n}")).unwrap());
        }
        hosts.push(host);
    }
    let new = world.feed(rss(&["New"]), 0).await;
    world.follow(&new);
    run(&world.refresher(vec![]), Which::Due).await;
    let first = world.asked(&new)[0];
    let times: Vec<_> = hosts.iter().flat_map(|host| world.asked(host)).collect();
    assert_eq!(times.len(), 400);
    let before = times.iter().filter(|at| **at < first).count();
    // Requests that run at the same time arrive in any order, more so on a busy computer. There the
    // line may also run empty, and then a new feed goes earlier.
    assert!(before <= 300, "{before}");
}

/// The list of what is left was made before that, and some stand in line.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_was_removed_is_not_asked() {
    for works in [false, true] {
        let mut world = World::new();
        world.limit = Some(Duration::from_mins(10));
        let host = world.feed(rss(&["Quick"]), 0).await;
        let held = world.held_feeds(6, "Held").await;
        held.iter().for_each(|held| {
            world.follow_as(&held.feed, works);
        });
        let quick = (0..20).map(|n| world.follow_as(&host.join(&format!("/{n}")).unwrap(), works));
        let quick: Vec<_> = quick.collect();
        let refresh = spawn(&world.refresher(vec![]), Which::Due);
        until(|| world.waiting.now() == 6).await;
        for feed in &quick[..19] {
            world.store.remove_feed(*feed).unwrap();
        }
        held.iter().for_each(Held::open);
        assert!(refresh.await.unwrap());
        let log = world.log.lock().unwrap();
        let paths = log.iter().filter(|(_, at)| !at.ends_with("/feed"));
        let paths: Vec<_> = paths.map(|(_, at)| at.split('/').next_back()).collect();
        assert_eq!(paths, [Some("19")], "works: {works}");
    }
}

/// Such as on a disk that does not answer for a moment. Otherwise the feeds that were not asked would
/// wait 15 minutes.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_of_the_database_leaves_no_feed_out() {
    for is_back_soon in [true, false] {
        let mut world = World::new();
        // Six are asked, twelve stand in line, and the others are only on the list.
        let dead = follow_dead(&mut world, 30).await;
        let refresher = world.refresher(vec![]);
        let refresh = || {
            let refresher = refresher.clone();
            let refresh = async move { refresher.refresh(Which::Due, |_| TODAY, || ()).await };
            tokio::spawn(refresh)
        };
        let rename = |from: &str, to: &str| {
            let sql = format!("ALTER TABLE {from} RENAME TO {to}");
            world.t.sql().execute_batch(&sql).unwrap();
        };
        let first = refresh();
        until(|| world.waiting.now() == 6).await;
        rename("subscription", "gone");
        // Because of this one, the first one makes its list again.
        let mut second = refresh();
        assert!(waits(&mut second).await);
        if is_back_soon {
            rename("gone", "subscription");
        }
        dead.iter().for_each(Held::open);
        let results = (first.await.unwrap(), second.await.unwrap());
        if !is_back_soon {
            assert!(results.0.is_err() && results.1.is_err());
            assert_eq!(world.times().len(), 6);
            rename("gone", "subscription");
        }
        run(&refresher, Which::Due).await;
        let asked = dead.iter().map(|held| world.asked(&held.feed).len());
        assert!(asked.eq([1; 30]), "{is_back_soon}");
    }
}

/// The list is made again a second after it is due at the latest.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_becomes_due_goes_before_the_dead_ones_in_line() {
    let asked_before = async |count| {
        let mut world = World::new();
        let dead = follow_dead(&mut world, count).await;
        let feed = world.feed(rss(&["One"]), 0).await;
        let id = world.follow_working(&feed);
        let due = Timestamp::now() + SignedDuration::from_millis(1500);
        change(&world.t, id, |state| state.next_at = Some(due));
        let refresh = spawn(&world.refresher(vec![]), Which::Due);
        let asked = || {
            let asked = |held: &&Held| !world.asked(&held.feed).is_empty();
            dead.iter().filter(asked).collect::<Vec<_>>()
        };
        let mut waited = due;
        // With five of them there is a place, so nobody has to end.
        until(|| {
            if count > 5 && Timestamp::now() > waited + SignedDuration::from_secs(3) {
                asked().into_iter().for_each(Held::open);
                waited = Timestamp::now();
            }
            !world.asked(&feed).is_empty()
        })
        .await;
        let before = asked().len();
        dead.iter().for_each(Held::open);
        assert!(refresh.await.unwrap());
        before
    };
    let (few, many) = tokio::join!(asked_before(5), asked_before(40));
    // On a busy computer the feed may miss the first round of places, but not the second.
    assert!(few == 5 && many < 18, "{few}, {many}");
}

/// Follows servers that do not answer until the test lets them hang up.
async fn follow_dead(world: &mut World, count: usize) -> Vec<Held> {
    // No request ends by itself.
    world.limit = Some(Duration::from_mins(10));
    let mut dead = vec![];
    for _ in 0..count {
        let server = world.held("", |_| vec![]).await;
        world.follow(&server.feed);
        dead.push(server);
    }
    dead
}

/// Follows feeds that answer at once and were never asked.
async fn follow_new(world: &mut World, count: usize) -> Vec<Uuid> {
    let mut feeds = vec![];
    for _ in 0..count {
        let feed = world.feed(rss(&["New"]), 0).await;
        feeds.push(world.follow(&feed));
    }
    feeds
}

fn unchecked(world: &World) -> usize {
    world.store.unread().unwrap().unchecked as usize
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_site_holds_one_place_and_not_those_behind_it() {
    let mut world = World::new();
    let dead = follow_dead(&mut world, 5).await;
    follow_new(&mut world, 40).await;
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| unchecked(&world) == 5).await;
    assert_eq!((world.titles().len(), world.waiting.now()), (40, 5));
    dead.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    assert_eq!((unchecked(&world), world.times().len()), (0, 45));
}

/// The UI counts the feeds that were checked, also those that bring nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_feed_that_fails_is_told_before_a_slow_one_ends() {
    let mut world = World::new();
    let dead = follow_dead(&mut world, 1).await;
    let missing = world.server(|_| status(404)).await;
    world.follow(&missing);
    let refresher = world
        .new_refresher(vec![])
        .telling_every(Duration::from_millis(500));
    let told = AtomicUsize::new(0);
    let news = || {
        told.fetch_add(1, Ordering::SeqCst);
    };
    let mut refresh = Box::pin(refresher.refresh(Which::Due, |_| TODAY, news));
    tokio::select! {
        _ = &mut refresh => panic!("the answer is held"),
        () = until(|| told.load(Ordering::SeqCst) == 1) => {}
    }
    assert_eq!(unchecked(&world), 1);
    dead[0].open();
    refresh.await.unwrap();
}

/// The refresh of the second import has nothing to do: the one that runs takes its feeds at once.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_during_another_one_does_not_wait_for_dead_sites() {
    let mut world = World::new();
    let dead = follow_dead(&mut world, 5).await;
    let later = world.feed(rss(&["Later"]), 0).await;
    let refresher = world.refresher(vec![]);
    let first = spawn(&refresher, Which::Due);
    until(|| world.waiting.now() == 5).await;
    let removed = world.follow(&later.join("/removed").unwrap());
    world.store.remove_feed(removed).unwrap();
    for n in 0..20 {
        world.follow(&later.join(&format!("/{n}")).unwrap());
    }
    let second = spawn(&refresher, Which::Due);
    until(|| unchecked(&world) == 5).await;
    assert_eq!(world.asked(&later).len(), 20);
    assert!(!first.is_finished());
    dead.iter().for_each(Held::open);
    assert!(first.await.unwrap());
    second.await.unwrap();
    assert_eq!((unchecked(&world), world.times().len()), (0, 25));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_goes_on_after_the_app_was_closed() {
    // With six dead sites, all others still stand in line then. With five, they are through.
    for (count, left) in [(6, 11), (5, 5)] {
        let mut world = World::new();
        let dead = follow_dead(&mut world, count).await;
        follow_new(&mut world, 11 - count).await;
        let refresh = spawn(&world.refresher(vec![]), Which::Due);
        until(|| world.waiting.now() == count && unchecked(&world) == left).await;
        refresh.abort();
        assert!(refresh.await.unwrap_err().is_cancelled());
        world.store = Arc::new(world.t.reopened());
        assert_eq!(unchecked(&world), left);
        dead.iter().for_each(Held::open);
        assert!(run(&world.refresher(vec![]), Which::Due).await);
        assert_eq!((unchecked(&world), world.titles().len()), (0, 11 - count));
        assert!(dead.iter().all(|held| world.asked(&held.feed).len() == 2));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn marking_all_as_done_during_an_import_leaves_what_comes_later() {
    let mut world = World::new();
    let feeds = world.held_feeds(14, "One").await;
    let folder = folder(&world.t, "Pier");
    for held in &feeds {
        let id = world.follow(&held.feed);
        place(&world.t, Some(folder), id);
    }
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| world.waiting.now() == 6).await;
    let is_asked = |held: &&Held| !world.asked(&held.feed).is_empty();
    feeds.iter().filter(is_asked).take(3).for_each(Held::open);
    until(|| world.titles().len() == 3).await;
    let list = ListId::Folder(folder);
    let moment = world.store.articles_in(list, None).unwrap().moment;
    feeds.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    assert_eq!(world.store.done_all(list, moment).unwrap().1, 3);
    assert_eq!(world.store.unread().unwrap().folders[&folder], 11);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_downloads_nothing_again_each_minute() {
    let mut world = World::new();
    let feed = world.feed(rss(&["One"]), 0).await;
    let id = world.follow_working(&feed);
    let full = "CREATE TRIGGER full_1 BEFORE INSERT ON fetch_state
            BEGIN SELECT RAISE(FAIL, 'full'); END;
        CREATE TRIGGER full_2 BEFORE INSERT ON item
            BEGIN SELECT RAISE(FAIL, 'full'); END;";
    world.t.sql().execute_batch(full).unwrap();
    let refresher = world.refresher(vec![]);
    assert!(run(&refresher, Which::Due).await);
    for _ in 0..3 {
        assert!(!run(&refresher, Which::Due).await);
    }
    assert_eq!(world.asked(&feed).len(), 1);
    assert!(world.state(id).next_at.unwrap() < Timestamp::now());
    // The user may always ask.
    run(&refresher, Which::All).await;
    assert_eq!(world.asked(&feed).len(), 2);
}

/// Plans the next check in so many minutes.
fn plan(world: &World, feed: Uuid, wait: i64) {
    change(&world.t, feed, |state| {
        state.next_at = Some(Timestamp::now() + minutes(wait));
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_healthy_feed_is_not_asked_for_each_dead_one() {
    let mut world = World::new();
    let healthy = world.feed(rss(&["One"]), 0).await;
    let id = world.follow_working(&healthy);
    plan(&world, id, 20);
    let mut dead = vec![];
    for _ in 0..4 {
        let feed = world.server(|_| broken()).await;
        let id = world.follow(&feed);
        change(&world.t, id, |state| {
            state.last_error = Some(FeedError::Network);
            state.failures = 1;
        });
        plan(&world, id, 20);
        dead.push(id);
    }
    let refresher = world.refresher(vec![]);
    for id in dead {
        plan(&world, id, -1);
        run(&refresher, Which::Due).await;
        assert_eq!(world.state(id).failures, 2, "this computer is online");
    }
    assert_eq!(world.asked(&healthy).len(), 1);
}

/// After waking, the first feeds may be asked before the network is back.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_before_the_first_answer_is_tried_again_soon_but_once() {
    let mut world = World::new();
    let early = world.server(|_| broken()).await;
    let early = world.follow_working(&early);
    let held = world.held_feed("One").await;
    let late = world.follow_working(&held.feed);
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| world.waiting.now() == 1 && world.state(early).failures == 1).await;
    held.open();
    refresh.await.unwrap();
    assert_eq!(
        (world.state(early).failures, due_in(&world.t, early)),
        (1, 5)
    );
    for feed in [early, late] {
        plan(&world, feed, -1);
    }
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(
        (world.state(early).failures, due_in(&world.t, early)),
        (2, 60)
    );
}

/// Only the first failure gets the early try, or a dead feed would be asked every 5 minutes.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_feed_that_is_due_alone_waits_longer_each_time() {
    let mut world = World::new();
    let dead = world.server(|_| broken()).await;
    let dead = world.follow_working(&dead);
    let healthy = world.feed(rss(&["One"]), 0).await;
    let id = world.follow_working(&healthy);
    plan(&world, id, 20);
    let mut seen = vec![];
    for _ in 0..3 {
        plan(&world, dead, -1);
        run(&world.refresher(vec![]), Which::Due).await;
        seen.push((world.state(dead).failures, due_in(&world.t, dead)));
    }
    assert_eq!(seen, [(1, 5), (2, 60), (3, 120)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_state_keeps_no_feed_from_being_asked() {
    for column in ["next_at", "paused_until"] {
        let mut world = World::new();
        let feed = world.feed(rss(&["One"]), 0).await;
        let id = world.follow_working(&feed);
        world
            .t
            .change(&format!("UPDATE fetch_state SET {column} = 'x'"));
        let refresher = world.refresher(vec![]);
        run(&refresher, Which::Due).await;
        assert_eq!(world.asked(&feed).len(), 1, "{column}");
        assert_eq!(world.titles(), ["One"]);
        assert_eq!(due_in(&world.t, id), 30, "the state is whole again");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clock_that_was_ahead_silences_a_feed_for_one_interval_at_most() {
    let world = World::new();
    let feed = world.follow_working(&url("https://a.example/feed"));
    let own = world.follow_working(&url("https://b.example/feed"));
    world
        .store
        .set_feed_interval(own, Some(Interval::H3))
        .unwrap();
    for feed in [feed, own] {
        plan(&world, feed, 20 * 60);
    }
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!((due_in(&world.t, feed), due_in(&world.t, own)), (30, 180));
}

fn busy() -> ResponseTemplate {
    status(429).insert_header("retry-after", "3600")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_asks_for_a_pause_gets_no_more_automatic_requests() {
    let mut world = World::new();
    let busy = "HTTP/1.1 429 Too Many Requests\r\nretry-after: 3600\r\ncontent-length: 0\r\n\
        connection: close\r\n\r\n";
    let held = world.held("", |_| busy.into()).await;
    let host = held.feed.clone();
    let mut feeds = vec![];
    for n in 0..20 {
        feeds.push(world.follow_working(&host.join(&format!("/{n}")).unwrap()));
    }
    let other = world.feed(rss(&["Other"]), 0).await;
    world.follow_working(&other);
    let refresher = world.refresher(vec![]);
    let refresh = spawn(&refresher, Which::Due);
    // Two run at a time.
    until(|| world.waiting.now() == 2).await;
    held.open();
    refresh.await.unwrap();
    assert_eq!(world.asked(&host).len(), 2);
    assert_eq!(world.asked(&other).len(), 1);
    let failed = feeds.iter().filter(|id| world.state(**id).failures > 0);
    assert_eq!(failed.count(), 2, "those that were not asked did not fail");
    // Neither do the next ones: the app starts one each minute.
    for refresher in [&refresher, &world.refresher(vec![])] {
        for _ in 0..5 {
            run(refresher, Which::Due).await;
        }
    }
    assert_eq!(world.asked(&host).len(), 2);
    // The user may ask, and is told once more.
    for clicks in 1..=2 {
        run(&refresher, Which::All).await;
        assert_eq!(world.asked(&host).len(), 2 + clicks);
    }
    run(&refresher, Which::Due).await;
    assert_eq!(world.asked(&host).len(), 4);
}

/// The pause ends at its time, or when the user asked and the host works again.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_is_asked_again_after_its_pause() {
    for by_click in [false, true] {
        let mut world = World::new();
        let count = AtomicUsize::new(0);
        let host = world
            .server(move |_| match count.fetch_add(1, Ordering::SeqCst) {
                0 if by_click => busy(),
                0 => status(503).insert_header("retry-after", "2"),
                _ => ok(&rss(&["One"])),
            })
            .await;
        let first = world.follow_working(&host);
        let refresher = world.refresher(vec![]);
        run(&refresher, Which::Due).await;
        for n in 0..9 {
            world.follow_working(&host.join(&format!("/{n}")).unwrap());
        }
        if by_click {
            run(&refresher, Which::Due).await;
            assert_eq!(world.asked(&host).len(), 1);
            run(&refresher, Which::All).await;
        } else {
            let again = async {
                while world.asked(&host).len() == 1 {
                    run(&refresher, Which::Due).await;
                    sleep(Duration::from_millis(50)).await;
                }
            };
            timeout(NEVER, again).await.expect("the pause ends");
            let times = world.asked(&host);
            // The clock of Windows has steps of 16 ms.
            let pause = times[1].duration_since(times[0]);
            assert!(pause >= Duration::from_millis(1900), "{pause:?}");
        }
        assert_eq!(world.asked(&host).len(), 10, "all but the first one");
        assert_eq!(world.state(first).failures, 1);
        // The app may ask by itself again, also when it was a click that ended the pause.
        world.follow_working(&host.join("/late").unwrap());
        run(&refresher, Which::Due).await;
        assert_eq!(world.asked(&host).len(), 11);
    }
}

/// Adding a feed is a click too: it asks, and what the host says holds for the next refresh.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_that_a_new_feed_brings_holds_for_its_host() {
    let mut world = World::new();
    let host = world.server(|_| busy()).await;
    world.follow_working(&host);
    let refresher = world.refresher(vec![]);
    let new = host.join("/new").unwrap();
    assert!(refresher.subscribe(&new, None).await.is_err());
    let asked = world.asked(&host).len();
    run(&refresher, Which::Due).await;
    assert_eq!(world.asked(&host).len(), asked);
}

/// They would not be asked, and then this computer would seem to be offline.
#[tokio::test(flavor = "multi_thread")]
async fn the_offline_check_asks_no_host_that_wants_a_pause() {
    let mut world = World::new();
    let host = world.server(|_| busy()).await;
    world.follow_working(&host);
    run(&world.refresher(vec![]), Which::Due).await;
    for n in 0..5 {
        let id = world.follow_working(&host.join(&format!("/{n}")).unwrap());
        plan(&world, id, 20);
    }
    let healthy = world.feed(rss(&["One"]), 0).await;
    let id = world.follow_working(&healthy);
    plan(&world, id, 20);
    let dead = world.server(|_| broken()).await;
    let dead = world.follow_working(&dead);
    // A new one does not know that a feed was reached a moment ago.
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(world.asked(&host).len(), 1);
    assert_eq!(world.asked(&healthy).len(), 1);
    assert_eq!(world.state(dead).failures, 1);
}

/// Nobody can tell then whether this computer is offline, and a pause can take a day: a dead feed would
/// be asked every 5 minutes for that long.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_counts_when_every_healthy_feed_wants_a_pause() {
    for (by_host, expected) in [
        (Some(true), [(1, 5), (2, 60), (3, 120)]),
        (Some(false), [(1, 5), (2, 60), (3, 120)]),
        // Without a healthy feed nothing speaks against being offline.
        (None, [(0, 5), (0, 5), (0, 5)]),
    ] {
        let mut world = World::new();
        let host = world.server(|_| busy()).await;
        if let Some(by_host) = by_host {
            let id = world.follow_working(&host.join("/healthy").unwrap());
            plan(&world, id, 20);
            if by_host {
                world.follow_working(&host);
                run(&world.refresher(vec![]), Which::Due).await;
            } else {
                change(&world.t, id, |state| {
                    state.paused_until = Some(Timestamp::now() + minutes(60));
                });
            }
        }
        let asked = world.asked(&host).len();
        let dead = world.server(|_| broken()).await;
        let dead = world.follow_working(&dead);
        let mut seen = vec![];
        for _ in 0..3 {
            plan(&world, dead, -1);
            // A new one does not know that a feed was reached a moment ago.
            run(&world.refresher(vec![]), Which::Due).await;
            seen.push((world.state(dead).failures, due_in(&world.t, dead)));
        }
        assert_eq!(seen, expected, "{by_host:?}");
        assert_eq!(world.asked(&host).len(), asked);
    }
}

/// The feeds that failed were all asked, so they cannot be probes, but they tell enough together.
#[tokio::test(flavor = "multi_thread")]
async fn being_offline_is_no_failure_while_another_feed_wants_a_pause() {
    for by_host in [None, Some(true), Some(false)] {
        let mut world = World::new();
        let mut feeds = vec![];
        for _ in 0..2 {
            let feed = world.server(|_| broken()).await;
            feeds.push(world.follow_working(&feed));
        }
        if let Some(by_host) = by_host {
            let host = world.server(|_| busy()).await;
            let id = world.follow_working(&host.join("/healthy").unwrap());
            plan(&world, id, 20);
            if by_host {
                for feed in &feeds {
                    plan(&world, *feed, 30);
                }
                world.follow_working(&host);
                run(&world.refresher(vec![]), Which::Due).await;
            } else {
                change(&world.t, id, |state| {
                    state.paused_until = Some(Timestamp::now() + minutes(60));
                });
            }
        }
        // The last ones are due alone, a while after the others failed.
        for due in [&feeds[..], &feeds, &feeds[..1], &feeds[1..2], &feeds] {
            for feed in due {
                plan(&world, *feed, -1);
            }
            run(&world.refresher(vec![]), Which::Due).await;
            for feed in due {
                let seen = (world.state(*feed).failures, due_in(&world.t, *feed));
                assert_eq!(seen, (0, 5), "{by_host:?}, {} due", due.len());
            }
        }
    }
}

/// The failure of the first says nothing about the network when the second one is asked.
#[tokio::test(flavor = "multi_thread")]
async fn two_dead_feeds_count_one_after_the_other_when_every_healthy_feed_wants_a_pause() {
    let mut world = World::new();
    let host = world.server(|_| busy()).await;
    let paused = world.follow_working(&host);
    plan(&world, paused, 20);
    change(&world.t, paused, |state| {
        state.paused_until = Some(Timestamp::now() + minutes(60));
    });
    for _ in 0..2 {
        // Followed only now, or it would be asked as a healthy one when the first fails.
        let feed = world.server(|_| broken()).await;
        let feed = world.follow_working(&feed);
        run(&world.refresher(vec![]), Which::Due).await;
        assert_eq!(world.state(feed).failures, 1);
        plan(&world, feed, 30);
    }
}

/// Several feeds on one host fail together when only that host is down.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_host_with_several_feeds_counts_when_every_healthy_feed_wants_a_pause() {
    let mut world = World::new();
    let host = world.server(|_| busy()).await;
    let paused = world.follow_working(&host);
    plan(&world, paused, 20);
    change(&world.t, paused, |state| {
        state.paused_until = Some(Timestamp::now() + minutes(60));
    });
    let dead = world.server(|_| broken()).await;
    let feeds = ["/one", "/two"].map(|path| world.follow_working(&dead.join(path).unwrap()));
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(feeds.map(|feed| world.state(feed).failures), [1, 1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_is_asked_for_no_more_after_a_pause() {
    for which in [Which::Due, Which::All] {
        let mut world = World::new();
        let feed = [world.feed(rss(&["One"]), 0).await];
        let api = world.server(|_| busy()).await;
        let source = Test {
            more: vec![api.clone(); 30],
            ..Test::of(&feed)
        };
        world.follow_working(&feed[0]);
        run(&world.refresher(vec![source]), which).await;
        assert_eq!(world.asked(&api).len(), 1);
        assert_eq!(world.titles(), ["One"]);
    }
}

/// Seven feeds, for six places: if they kept theirs, none could ask for more, and nothing would ever
/// be refreshed again.
#[tokio::test(flavor = "multi_thread")]
async fn asking_for_more_takes_no_place_from_the_round() {
    let mut world = World::new();
    let mut feeds = vec![];
    for _ in 0..7 {
        let feed = world.feed(rss(&["One"]), 50).await;
        world.follow_working(&feed);
        feeds.push(feed);
    }
    let api = world.server(|_| status(200).set_body_string("1")).await;
    let source = Test {
        more: vec![api.clone()],
        ..Test::of(&feeds)
    };
    let refresh = spawn(&world.refresher(vec![source]), Which::Due);
    let ended = timeout(NEVER, refresh).await;
    assert!(ended.expect("it ends").unwrap());
    assert_eq!(world.asked(&api).len(), 7);
}

/// From this size on, in bytes, a feed is read alone.
const LARGE: usize = 5_000_000;

/// A feed of more than that.
fn large_rss(title: &str) -> String {
    format!("{}<!--{}-->", rss(&[title]), "x".repeat(LARGE))
}

/// Six hostile ones of 30 MB would take 3 GB together.
#[tokio::test(flavor = "multi_thread")]
async fn large_feeds_are_read_one_at_a_time() {
    let mut world = World::new();
    let mut feeds = vec![];
    for n in 0..6 {
        let xml = if n % 2 == 0 {
            large_rss("One")
        } else {
            rss(&["One"])
        };
        let feed = world.feed(xml, 0).await;
        world.follow_working(&feed);
        feeds.push(feed);
    }
    let reading = Arc::new(Semaphore::new(0));
    let source = Test {
        reading: Some(reading.clone()),
        ..Test::of(&feeds)
    };
    let [small, large] = source.read.clone();
    let refresh = spawn(&world.refresher(vec![source]), Which::Due);
    // The small ones do not wait for the large one that is read.
    until(|| world.times().len() == 6 && small.now() == 3 && large.now() == 1).await;
    // Time for another one to begin, if it could.
    tokio::time::sleep(Duration::from_millis(200)).await;
    reading.close();
    let ended = timeout(NEVER, refresh).await;
    assert!(ended.expect("it ends").unwrap());
    assert_eq!((small.most(), large.most()), (3, 1));
    assert_eq!(world.titles().len(), 6);
}

/// One that kept the others from being read while it waits for a place would wait forever: they have
/// all places.
#[tokio::test(flavor = "multi_thread")]
async fn a_large_feed_that_asks_for_more_stops_no_others() {
    let mut world = World::new();
    let mut feeds = vec![];
    for _ in 0..8 {
        let feed = world.feed(large_rss("One"), 0).await;
        world.follow_working(&feed);
        feeds.push(feed);
    }
    let api = world.server(|_| status(200).set_body_string("1")).await;
    let source = Test {
        more: vec![api.clone()],
        ..Test::of(&feeds)
    };
    let refresher = world.refresher(vec![source]);
    let ended = timeout(NEVER, run(&refresher, Which::Due)).await;
    assert!(ended.expect("it ends"));
    assert_eq!(world.asked(&api).len(), 8);
}

/// The limit for feeds is higher than that for pages.
#[tokio::test(flavor = "multi_thread")]
async fn a_very_large_page_is_not_searched_for_feeds() {
    let mut world = World::new();
    let feed = world.feed(rss(&["One"]), 0).await;
    let page = |size| {
        let link = format!("<link rel=alternate type=application/rss+xml href={feed}>");
        let page = format!("<html><head>{link}</head><body>{}", "x".repeat(size));
        status(200).set_body_raw(page, "text/html")
    };
    let (small, large) = (page(1_000), page(10_000_000));
    let site = world.server(move |path| match path {
        "/small" => small.clone(),
        _ => large.clone(),
    });
    let site = site.await;
    let refresher = world.refresher(vec![]);
    let add = |path: &str| {
        let (link, refresher) = (site.join(path).unwrap(), &refresher);
        async move { refresher.subscribe(&link, None).await }
    };
    let refused = add("/large").await;
    let too_large = PipelineError::Fetch(FetchError::TooLarge);
    assert_eq!(refused.unwrap_err().to_string(), too_large.to_string());
    assert!(world.titles().is_empty());
    add("/small").await.unwrap();
    assert_eq!(world.titles(), ["One"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_worked_before_being_offline_still_goes_first() {
    let mut world = World::new();
    let new = follow_new(&mut world, 3).await;
    // With five others it takes all places.
    let working = world.held_feeds(6, "One").await;
    for held in &working {
        let id = world.follow_working(&held.feed);
        // As it is left after a refresh without a network.
        change(&world.t, id, |state| {
            state.last_error = Some(FeedError::Network)
        });
    }
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| world.waiting.now() == 6).await;
    assert_eq!((world.times().len(), unchecked(&world)), (6, new.len()));
    working.iter().for_each(Held::open);
    refresh.await.unwrap();
    assert_eq!(unchecked(&world), 0);
}

/// Both find this computer offline. Each takes back its own failure, not that of the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_is_taken_back_by_the_refresh_that_asked_last() {
    let mut world = World::new();
    // It passes four times: six feeds are asked at a time.
    world.limit = Some(Duration::from_secs(1));
    let mut feeds = vec![];
    for _ in 0..13 {
        let silent = world.held("", |_| vec![]).await;
        feeds.push(world.follow(&silent.feed));
    }
    let refresher = world.refresher(vec![]);
    let first = spawn(&refresher, Which::Due);
    until(|| world.waiting.now() == 6).await;
    assert!(run(&refresher, Which::All).await && first.await.unwrap());
    let failures: Vec<_> = feeds.iter().map(|id| world.state(*id).failures).collect();
    // The first one asked six of them.
    assert_eq!(failures.iter().sum::<u32>(), 6, "{failures:?}");
}

// After sleep

/// Right after waking there is often no network, and a refresh would leave all feeds for 5 minutes.
#[tokio::test(flavor = "multi_thread")]
async fn after_waking_offline_feeds_are_asked_again_soon() {
    let mut world = World::new();
    let is_online = Arc::new(AtomicBool::new(false));
    let mut links = vec![];
    for _ in 0..3 {
        let is_online = is_online.clone();
        let answer = move |_: &str| match is_online.load(Ordering::SeqCst) {
            true => ok(&rss(&["One"])),
            false => broken(),
        };
        links.push(world.server(answer).await);
    }
    // One was never asked before.
    let feeds = [
        world.follow_working(&links[0]),
        world.follow_working(&links[1]),
        world.follow(&links[2]),
    ];
    // The same one all the time, which knows that it asked them a moment ago.
    let refresher = world.refresher(vec![]);
    run(&refresher, Which::Due).await;
    for asked in 2..=3 {
        assert_eq!(feeds.map(|feed| due_in(&world.t, feed)), [5; 3]);
        assert_eq!(world.store.hasten_offline().unwrap(), 3);
        // Also those that are due already still wait for the network.
        assert_eq!(world.store.hasten_offline().unwrap(), 3);
        is_online.store(asked == 3, Ordering::SeqCst);
        run(&refresher, Which::Due).await;
        assert!(links.iter().all(|link| world.asked(link).len() == asked));
    }
    for feed in feeds {
        let state = world.state(feed);
        assert_eq!((state.failures, state.last_error), (0, None));
    }
    assert_eq!(world.store.hasten_offline().unwrap(), 0);
}

/// The login page of a hotel answers one feed, and the others still have no network.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_fails_after_another_was_reached_waits_for_the_network_too() {
    let mut world = World::new();
    let login = world.feed(rss(&["Login"]), 0).await;
    world.follow_working(&login);
    let is_online = Arc::new(AtomicBool::new(false));
    let mut held = vec![];
    for _ in 0..3 {
        let is_online = is_online.clone();
        let answer = move |_: &str| match is_online.load(Ordering::SeqCst) {
            true => answer("application/rss+xml", rss(&["One"]).as_bytes()),
            false => vec![],
        };
        held.push(world.held("", answer).await);
    }
    let feeds = [0, 1, 2].map(|n: usize| world.follow_working(&held[n].feed));
    let refresher = world.refresher(vec![]);
    let refresh = spawn(&refresher, Which::Due);
    until(|| world.titles() == ["Login"] && world.waiting.now() == 3).await;
    held.iter().for_each(Held::open);
    refresh.await.unwrap();
    for round in 0..4 {
        for feed in feeds {
            assert_eq!((world.state(feed).failures, due_in(&world.t, feed)), (1, 5));
        }
        assert_eq!(world.store.hasten_offline().unwrap(), 3);
        is_online.store(round == 3, Ordering::SeqCst);
        run(&refresher, Which::Due).await;
    }
    for feed in feeds {
        let state = world.state(feed);
        assert_eq!((state.failures, state.last_error), (0, None));
    }
    assert_eq!(world.store.hasten_offline().unwrap(), 0);
}

/// What it gains ends with the 5 minutes after its first failure.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_server_is_not_asked_more_often_after_sleep() {
    let mut world = World::new();
    let healthy = world.feed(rss(&["One"]), 0).await;
    world.follow_working(&healthy);
    let dead = world.server(|_| broken()).await;
    let feed = world.follow_working(&dead);
    let seen = || (world.state(feed).failures, due_in(&world.t, feed));
    let refresher = world.refresher(vec![]);
    run(&refresher, Which::Due).await;
    assert_eq!(seen(), (1, 5));
    assert_eq!(world.store.hasten_offline().unwrap(), 1);
    // A new one does not know when it failed first, as if that was long ago.
    let refresher = world.refresher(vec![]);
    run(&refresher, Which::Due).await;
    assert_eq!(seen(), (2, 60));
    let asked = world.asked(&dead).len();
    for (failures, error, has_worked) in [
        (2, FeedError::Network, true),
        (4, FeedError::Timeout, true),
        // It never worked.
        (1, FeedError::Network, false),
        // Not for want of a network.
        (0, FeedError::Server, true),
        (1, FeedError::Server, true),
    ] {
        change(&world.t, feed, |state| {
            state.failures = failures;
            state.last_error = Some(error);
            state.interval = has_worked.then_some(Duration::from_mins(30));
        });
        plan(&world, feed, 20);
        assert_eq!(world.store.hasten_offline().unwrap(), 0, "{error:?}");
        assert_eq!(due_in(&world.t, feed), 20);
        run(&refresher, Which::Due).await;
        assert_eq!(world.asked(&dead).len(), asked);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_holds_after_sleep() {
    let mut world = World::new();
    let link = world.feed(rss(&["One"]), 0).await;
    let [paused, was_paused, removed] = ["/a", "/b", "/c"].map(|path| {
        let feed = world.follow_working(&link.join(path).unwrap());
        change(&world.t, feed, |state| {
            state.last_error = Some(FeedError::Timeout);
        });
        plan(&world, feed, 60);
        feed
    });
    for (feed, end) in [(paused, 60), (was_paused, -1)] {
        change(&world.t, feed, |state| {
            state.paused_until = Some(Timestamp::now() + minutes(end));
        });
    }
    world.store.remove_feed(removed).unwrap();
    assert_eq!(world.store.hasten_offline().unwrap(), 1);
    assert_eq!(due_in(&world.t, paused), 60);
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(world.asked(&link).len(), 1);
    assert_eq!(world.state(was_paused).last_error, None);
}

/// Whoever is next may give up before it learns that it is.
#[tokio::test]
async fn whoever_leaves_the_queue_lets_the_next_one_start() {
    let pace = Pace::new();
    let link = url("https://a.example/");
    let first = pace.turn(&link, None).await;
    let _second = pace.turn(&link, None).await;
    let mut third = Box::pin(pace.turn(&link, None));
    let mut fourth = Box::pin(pace.turn(&link, None));
    assert!(waits(&mut third).await);
    assert!(waits(&mut fourth).await);
    drop(first);
    // It looks, and sees that the third one goes before it.
    let leaves = async {
        sleep(Duration::from_millis(20)).await;
        drop(third);
    };
    let (started, ()) = tokio::join!(timeout(NEVER, fourth), leaves);
    assert!(started.is_ok());
}

/// The state of the feed that stays, so that its next check can be answered with "not modified".
#[tokio::test(flavor = "multi_thread")]
async fn after_a_merge_the_state_is_that_of_the_feed_that_stays() {
    let mut world = World::new();
    let site = world
        .server(|path| match path {
            "/feed" => redirect("/feed/"),
            _ => ok(&rss(&["One"])).insert_header("etag", "\"1\""),
        })
        .await;
    let old = world.follow_working(&site);
    let new = world.follow(&site.join("/feed/").unwrap());
    // A feed without dates keeps what was measured.
    change(&world.t, new, |state| {
        state.next_at = Some(Timestamp::now() + minutes(60));
        state.interval = Some(Duration::from_mins(90));
        state.etag = Some("\"0\"".into());
    });
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(followed(&world.t), [new]);
    let state = world.state(new);
    assert_eq!(state.etag.as_deref(), Some("\"1\""));
    assert_eq!(state.interval, Some(Duration::from_mins(90)));
    assert!(world.state(old).etag.is_none());
}

/// Removed before the site moved, and added again by the same link.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_feed_that_is_added_again_by_its_old_link_is_the_same_feed() {
    let mut world = World::new();
    let site = world
        .server(|path| match path {
            "/feed" => redirect("/feed/"),
            _ => ok(&rss(&["One"])),
        })
        .await;
    let new = site.join("/feed/").unwrap();
    let id = world.refresher(vec![]).subscribe(&new, None).await.unwrap();
    let article = world.store.latest(10).unwrap()[0].id;
    world.store.set_done(article, true).unwrap();
    let sql = "UPDATE feed SET url = ?1";
    world.t.sql().execute(sql, [site.as_str()]).unwrap();
    world.store.remove_feed(id).unwrap();

    let added = world.refresher(vec![]).subscribe(&site, None).await;
    assert_eq!(added.unwrap(), id);
    assert_eq!(address(&world.t, id), new.as_str());
    let home = world.store.home(Timestamp::now(), TODAY, None).unwrap();
    assert!(home.priority.is_empty() && home.rest.items.is_empty());
}

// A feed whose content takes too much memory

/// 30 items of one-letter lists, each of 330 KB. `inside` is what else the item with this number has.
fn hostile_lists(inside: impl Fn(usize) -> String) -> ParsedFeed {
    let list = "<li>a".repeat(330_000 / 5);
    let items = (0..30).map(|n| {
        let inside = inside(n);
        format!("<item>{inside}<description><![CDATA[{n}{list}]]></description></item>")
    });
    let items: String = items.collect();
    let channel = format!("<title>Pier</title>{items}");
    parsed("https://a.example/feed", &channel)
}

/// An RSS feed that came from this address.
fn parsed(address: &str, channel: &str) -> ParsedFeed {
    let answer = Response {
        final_url: url(address),
        status: 200,
        body: format!("<rss version='2.0'><channel>{channel}</channel></rss>"),
        content_type: None,
        etag: None,
        last_modified: None,
        retry_after: None,
    };
    FeedSource.parse(&answer).unwrap()
}

fn keys(feed: &ParsedFeed) -> HashSet<String> {
    feed.items.iter().map(|item| item.key.clone()).collect()
}

#[test]
fn items_beyond_the_memory_of_a_feed_keep_all_but_their_text() {
    let read = || {
        hostile_lists(|n| {
            let date = "Sat, 26 Dec 2026 10:00:00 GMT";
            format!(
                "<title>T{n}</title><link>https://a.example/{n}</link><pubDate>{date}</pubDate>"
            )
        })
    };
    let feed = read();
    assert_eq!(feed.items.len(), 30);
    assert!(!feed.items[0].blocks.is_empty());
    let first_empty = feed.items.iter().position(|item| item.blocks.is_empty());
    assert!(first_empty.unwrap() < 20, "{first_empty:?}");
    for (n, item) in feed.items.iter().enumerate() {
        assert_eq!(item.metadata.title.as_ref().unwrap().value, format!("T{n}"));
        assert_eq!(item.link, Some(url(&format!("https://a.example/{n}"))));
        assert!(item.metadata.published.is_some());
        // The reader loads its page.
        assert!(n < first_empty.unwrap() || item.is_excerpt);
    }
    // Nothing was read of the last one, not even to be left out.
    assert_eq!(feed.items[29].metadata.word_count, 0);
    let found = keys(&feed);
    assert_eq!((found.len(), &found), (30, &keys(&read())));
}

/// Without a title, an ID or a link, only the text tells them apart.
#[test]
fn items_beyond_the_memory_of_a_feed_stay_apart_without_a_title() {
    assert_eq!(keys(&hostile_lists(|_| String::new())).len(), 30);
}

// Adding a feed

#[tokio::test(flavor = "multi_thread")]
async fn adding_a_feed_never_waits_for_a_refresh() {
    let mut world = World::new();
    let slow = world.held_feed("Slow").await;
    let slow_link = &slow.feed;
    let new = world.feed(rss(&["New"]), 0).await;
    let id = world.follow_working(slow_link);
    let refresher = world.refresher(vec![]);
    let refresh = spawn(&refresher, Which::Due);
    until(|| world.waiting.now() == 1).await;
    // All of this happens while the other feed gets no answer.
    let both = async {
        assert_eq!(refresher.subscribe(slow_link, None).await.unwrap(), id);
        refresher.subscribe(&new, None).await.unwrap();
    };
    timeout(NEVER, both).await.expect("it waits for nobody");
    assert!(!refresh.is_finished());
    slow.open();
    refresh.await.unwrap();
    // The one that was being fetched was not fetched a second time.
    assert_eq!(world.asked(slow_link).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_links_of_the_web_are_asked() {
    let world = World::new();
    for link in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "mailto:a@b.example",
    ] {
        let added = world.refresher(vec![]).subscribe(&url(link), None).await;
        let is_refused = matches!(added, Err(PipelineError::Fetch(FetchError::BadScheme)));
        assert!(is_refused, "{link}: {added:?}");
    }
}

// Feeds that stop, and come back

/// What a server says about a feed that is gone for good.
const GONE: u16 = 410;

impl World {
    /// A feed that worked before, at a host with a public name: one of this computer is at home, and
    /// never stops.
    async fn public(
        &mut self,
        host: &str,
        answer: impl Fn(&str) -> ResponseTemplate + Send + Sync + 'static,
    ) -> Uuid {
        let port = self.server(answer).await.port().unwrap();
        let feed = self.named(host, port, "feed");
        self.follow_working(&feed)
    }

    /// One that always works.
    async fn witness(&mut self) -> Uuid {
        self.public("witness.example", |_| ok(&rss(&["News"])))
            .await
    }

    /// Reaches the feeds with public names, too.
    fn refresher_of_all(&self) -> Arc<Refresher> {
        let names = self.names.clone();
        self.refresher(vec![Test {
            names,
            ..Test::with_gap(0)
        }])
    }

    /// How often the server of a public host was asked.
    fn hits(&self, host: &str) -> usize {
        let port = self.names[host];
        self.asked(&url(&format!("http://127.0.0.1:{port}/"))).len()
    }

    /// Lets a day pass for a feed, which is due then.
    fn next_day(&self, feed: Uuid) {
        let day = SignedDuration::from_hours(24);
        change(&self.t, feed, |state| {
            for time in [&mut state.failing.since, &mut state.failing.counted_at] {
                *time = time.map(|time| time - day);
            }
            state.next_at = Some(Timestamp::now() - minutes(1));
        });
    }

    /// Refreshes on so many days, each time as after a restart: a refresher leaves a feed alone that it
    /// asked a moment ago.
    async fn days(&self, feeds: &[Uuid], count: usize) {
        for _ in 0..count {
            feeds.iter().for_each(|feed| self.next_day(*feed));
            run(&self.refresher_of_all(), Which::Due).await;
        }
    }

    fn counted(&self, feed: Uuid) -> (u32, u32) {
        let failing = self.state(feed).failing;
        (failing.days, failing.gone_days)
    }

    fn is_stopped(&self, feed: Uuid) -> bool {
        self.t.info(feed).stopped.is_some()
    }

    /// Makes a feed a stopped one, which is due when `next` minutes have passed.
    fn stop(&self, feed: Uuid, next: i64) -> FetchState {
        change(&self.t, feed, |state| {
            state.etag = Some("\"old\"".into());
            state.last_modified = Some("yesterday".into());
            state.failures = 12;
            state.last_error = Some(FeedError::Gone);
            state.failing.since = Some(common::days_ago(40));
            state.failing.days = 12;
            state.failing.gone_days = 3;
            state.failing.counted_at = Some(common::days_ago(1));
            state.stopped_at = Some(common::days_ago(1));
            state.next_at = Some(Timestamp::now() + minutes(next));
        });
        self.state(feed)
    }
}

const MONTH: i64 = 30 * 24 * 60;

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_is_gone_stops_after_three_days_of_refreshes() {
    let mut world = World::new();
    let gone = world.public("gone.example", |_| status(GONE)).await;
    let missing = world.public("missing.example", |_| status(404)).await;
    let witness = world.witness().await;
    let all = [gone, missing, witness];
    world.days(&all, 2).await;
    assert_eq!(
        (world.counted(gone), world.is_stopped(gone)),
        ((2, 2), false)
    );
    // Clicks add no day.
    let refresher = world.refresher_of_all();
    for _ in 0..5 {
        run(&refresher, Which::All).await;
    }
    assert_eq!(world.counted(gone), (2, 2));
    world.days(&all, 1).await;
    assert!(world.is_stopped(gone));
    assert_eq!(due_in(&world.t, gone), MONTH);
    assert_eq!(
        (world.counted(missing), world.is_stopped(missing)),
        ((3, 0), false)
    );
    assert_eq!(world.counted(witness), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_days_do_not_count() {
    let mut world = World::new();
    let feeds = [
        world.public("a.example", |_| broken()).await,
        world.public("b.example", |_| broken()).await,
    ];
    world.days(&feeds, 3).await;
    assert_eq!(world.hits("a.example"), 3);
    for feed in feeds {
        assert_eq!(
            (world.counted(feed), world.is_stopped(feed)),
            ((0, 0), false)
        );
    }
}

/// As in a hotel: each request is answered, but with a page.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_page_for_every_site_does_not_count() {
    let mut world = World::new();
    let page = |_: &str| login_page();
    let feeds = [
        world.public("a.example", page).await,
        world.public("b.example", page).await,
    ];
    world.days(&feeds, 3).await;
    assert_eq!(world.hits("a.example"), 3);
    for feed in feeds {
        assert_eq!(world.state(feed).last_error, Some(FeedError::NotAFeed));
        assert_eq!(
            (world.counted(feed), world.is_stopped(feed)),
            ((0, 0), false)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_only_feed_of_somebody_never_stops() {
    let mut world = World::new();
    let only = world.public("only.example", |_| status(GONE)).await;
    world.days(&[only], 4).await;
    assert_eq!(world.hits("only.example"), 4);
    assert_eq!(
        (world.counted(only), world.is_stopped(only)),
        ((0, 0), false)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_feeds_on_one_host_are_no_witness_for_each_other() {
    let mut world = World::new();
    let answer = |path: &str| match path {
        "/feed" => status(GONE),
        _ => ok(&rss(&["One"])),
    };
    let gone = world.public("a.example", answer).await;
    let works = world.follow_working(&url("https://a.example/works"));
    world.days(&[gone, works], 1).await;
    assert_eq!(world.state(works).last_error, None);
    assert_eq!(world.counted(gone), (0, 0));
    let witness = world.witness().await;
    world.days(&[gone, works, witness], 1).await;
    assert_eq!(world.counted(gone), (1, 1));
}

/// Such a server may be off for a holiday. That it works says nothing about the network outside, either.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_at_home_never_stops_and_is_no_witness() {
    let mut world = World::new();
    let off = world.server(|_| status(GONE)).await;
    let off = world.follow_working(&off);
    let on = world.feed(rss(&["Home"]), 0).await;
    let on = world.follow_working(&on);
    let gone = world.public("gone.example", |_| status(GONE)).await;
    world.days(&[off, on, gone], 4).await;
    assert_eq!(world.state(on).last_error, None);
    assert_eq!((world.counted(off), world.counted(gone)), ((0, 0), (0, 0)));
    let witness = world.witness().await;
    world.days(&[off, gone, witness], 4).await;
    assert_eq!((world.counted(off), world.is_stopped(off)), ((0, 0), false));
    assert!(world.is_stopped(gone));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_is_asked_after_30_days_and_not_before() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| status(404)).await;
    let witness = world.witness().await;
    world.stop(dead, MONTH - 1);
    for _ in 0..2 {
        // As after a restart.
        world.store = Arc::new(world.t.reopened());
        let refresher = world.refresher_of_all();
        for which in [Which::Due, Which::All] {
            world.next_day(witness);
            run(&refresher, which).await;
        }
    }
    assert_eq!(
        (world.hits("dead.example"), world.hits("witness.example")),
        (0, 4)
    );
    plan(&world, dead, -1);
    run(&world.refresher_of_all(), Which::All).await;
    assert_eq!(
        (world.hits("dead.example"), due_in(&world.t, dead)),
        (1, MONTH)
    );
    assert_eq!(world.state(dead).last_error, Some(FeedError::NotFound));
    assert!(world.is_stopped(dead));
}

/// The Mac woke up without a network on just that day.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_is_asked_again_soon_when_this_computer_was_offline() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| broken()).await;
    world.stop(dead, -1);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!((world.is_stopped(dead), due_in(&world.t, dead)), (true, 5));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_comes_back_with_a_known_entry() {
    let mut world = World::new();
    let feed = world
        .public("back.example", |_| ok(&rss(&["Old", "New"])))
        .await;
    world.t.created(item(feed, "Old"));
    world.stop(feed, -1);
    run(&world.refresher_of_all(), Which::Due).await;
    let state = world.state(feed);
    assert_eq!((state.failures, state.last_error), (0, None));
    assert_eq!((state.failing, state.stopped_at), Default::default());
    assert_eq!(due_in(&world.t, feed), 30);
    assert!(world.titles().contains(&"New".into()));
}

/// Somebody else may have bought the address.
#[tokio::test(flavor = "multi_thread")]
async fn another_feed_at_the_address_is_not_saved() {
    for titles in [&["Casino"][..], &[]] {
        let mut world = World::new();
        let more = world.server(|_| status(200).set_body_string("7")).await;
        let feed = world
            .public("sold.example", move |_| ok(&rss(titles)))
            .await;
        let saved = world.t.created(item(feed, "Old"));
        world.store.set_saved(saved, true).unwrap();
        world.stop(feed, -1);
        let refresher = world.refresher(vec![Test {
            names: world.names.clone(),
            more: vec![more.clone()],
            ..Test::with_gap(0)
        }]);
        run(&refresher, Which::Due).await;
        assert_eq!(world.titles(), ["Old"]);
        assert_eq!(world.store.saved(None).unwrap().items.len(), 1);
        let state = world.state(feed);
        assert_eq!(state.last_error, Some(FeedError::OtherFeed));
        assert!(world.is_stopped(feed));
        assert_eq!(due_in(&world.t, feed), MONTH);
        assert!(world.asked(&more).is_empty(), "a stranger sends us nowhere");
        // The user looks at it, and then agrees.
        let answer = refresher.retry(feed, false).await;
        assert!(
            matches!(answer, Err(PipelineError::OtherFeed)),
            "{answer:?}"
        );
        assert_eq!(world.titles(), ["Old"]);
        refresher.retry(feed, true).await.unwrap();
        assert!(!world.is_stopped(feed));
        assert_eq!(world.titles().len(), 1 + titles.len());
    }
}

/// The site and its icon were those of the owner before.
#[tokio::test(flavor = "multi_thread")]
async fn another_feed_that_the_user_accepts_loses_the_old_site() {
    let old = url("https://old.example/");
    let secret = "https://casino.example/?token=abcdefghijklmnopqrstuvwxyz0123456789";
    for (titles, named, expected) in [
        // It is known, so its owner is the same.
        (&["Old"][..], "", Some("https://old.example/")),
        (&["Casino"], "", None),
        (
            &["Casino"],
            "https://casino.example/",
            Some("https://casino.example/"),
        ),
        (&["Casino"], secret, None),
    ] {
        let mut world = World::new();
        let feed = world
            .public("sold.example", move |_| {
                ok(&rss(titles).replace("https://pier.example/", named))
            })
            .await;
        let link = world.store.feed(feed).unwrap().unwrap().url;
        world.store.add_feed(&link, "Sold", Some(&old)).unwrap();
        world.t.created(item(feed, "Old"));
        world.stop(feed, -1);
        world.refresher_of_all().retry(feed, true).await.unwrap();
        // As it is stored, because `FeedInfo` would hide a secret.
        let site = world.t.site(feed);
        assert_eq!(site.as_deref(), expected, "{titles:?} {named}");
    }
}

/// The site leads this address to the feed of the catalogue, until somebody else has it.
#[tokio::test(flavor = "multi_thread")]
async fn another_address_with_a_new_owner_is_not_the_feed_of_the_catalogue() {
    let noema = catalogue_feed("noema");
    for (title, is_pasted, is_noema) in [
        ("Old", false, true),
        ("Casino", false, false),
        // Nobody asks whether it is still the same.
        ("Casino", true, false),
        ("Old", true, false),
    ] {
        let mut world = World::new();
        let feed = world
            .public("noemamag.com", move |_| ok(&rss(&[title])))
            .await;
        assert_eq!(world.t.mark(noema), marks::followed(feed));
        world.t.created(item(feed, "Old"));
        world.stop(feed, -1);
        let refresher = world.refresher_of_all();
        if is_pasted {
            let link = world.store.feed(feed).unwrap().unwrap().url;
            assert_eq!(refresher.subscribe(&link, None).await.unwrap(), feed);
        } else {
            refresher.retry(feed, true).await.unwrap();
        }
        assert!(!world.is_stopped(feed));
        let is_followed = world.t.mark(noema) == marks::followed(feed);
        assert_eq!(is_followed, is_noema, "{title}, pasted: {is_pasted}");
    }
}

/// The file knows no site, and the old one may be of another owner. The feed itself names one.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_is_imported_takes_the_site_that_it_names() {
    for is_removed in [false, true] {
        let mut world = World::new();
        let feed = world
            .public("a.example", |_| ok(&rss(&["Old", "New"])))
            .await;
        let link = world.store.feed(feed).unwrap().unwrap().url;
        let old = url("https://old.example/");
        world.store.add_feed(&link, "Sold", Some(&old)).unwrap();
        world.stop(feed, MONTH);
        if is_removed {
            world.store.remove_feed(feed).unwrap();
        }
        let line = Outline::Feed(NewFeed {
            url: link,
            name: None,
            site: None,
        });
        world.store.add_outlines(&[line]).unwrap();
        assert_eq!(world.t.site(feed), None);
        run(&world.refresher_of_all(), Which::Due).await;
        let site = world.t.site(feed);
        assert_eq!(site.as_deref(), Some("https://pier.example/"));
        assert_eq!(world.t.info(feed).own_title, "Sold", "the name stays");
    }
}

/// A feed of the blog with one entry. ID, link and title are always the same.
fn harbour(text: &str, date: &str) -> ResponseTemplate {
    ok(&format!(
        "<rss version='2.0'><channel><title>Blog</title><item>
         <title>The harbour</title><guid isPermaLink='false'>7</guid>
         <link>https://blog.example/harbour</link>{date}
         <description>{text}</description></item></channel></rss>"
    ))
}

const JANUARY_1: &str = "<pubDate>01 Jan 2026 10:00:00 GMT</pubDate>";
const JANUARY_5: &str = "<pubDate>05 Jan 2026 10:00:00 GMT</pubDate>";

/// A new owner lists an old story again, with the same ID, link and title, and answers from the same address.
/// The user follows it all the same, by either way. What they saved stays on show.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_owner_never_replaces_a_saved_text() {
    let honest = "The council voted, and the lamp in the harbour stays where it is.";
    // The short one would otherwise put its own title over the old words.
    for (by_pasting, is_saved, lie) in [
        (
            false,
            true,
            "The casino is open, and the lamp in the harbour was sold to it.",
        ),
        (
            true,
            true,
            "The casino is open, and the lamp in the harbour was sold to it.",
        ),
        (false, true, "Casino!"),
        (
            false,
            false,
            "The casino is open, and the lamp in the harbour was sold to it.",
        ),
        (false, false, "Casino!"),
    ] {
        let mut world = World::new();
        let is_sold = Arc::new(AtomicBool::new(false));
        let sold = is_sold.clone();
        let blog = world
            .public("blog.example", move |_| match sold.load(Ordering::SeqCst) {
                false => harbour(honest, JANUARY_1),
                true => harbour(lie, JANUARY_5),
            })
            .await;
        run(&world.refresher_of_all(), Which::Due).await;
        let id = world.store.latest(9).unwrap()[0].id;
        world.store.set_saved(id, is_saved).unwrap();
        let shown = |world: &World| {
            let article = world.store.article(id).unwrap().unwrap();
            plain_text(&article.blocks)
        };
        assert_eq!(shown(&world), honest);

        is_sold.store(true, Ordering::SeqCst);
        world.stop(blog, -1);
        let refresher = world.refresher_of_all();
        match by_pasting {
            true => {
                let url = world.store.feed(blog).unwrap().unwrap().url;
                world.store.add_feed(&url, "Blog", None).unwrap();
                run(&refresher, Which::Due).await;
            }
            false => refresher.retry(blog, true).await.unwrap(),
        }
        assert!(!world.is_stopped(blog));
        let expected = if is_saved { honest } else { lie };
        assert_eq!(shown(&world), expected, "{by_pasting} {lie}");
        // The other one is not lost.
        let kept = world.store.kept_versions(id).unwrap();
        let other = if is_saved { lie } else { honest };
        assert_eq!(kept.len(), 1);
        assert_eq!(plain_text(&kept[0].blocks), other);
    }
}

/// The user follows a stopped feed again while its server wants a pause, or follows an address that leads to it.
/// Nobody asks them then whether it is the same feed, so its new words are not a correction by the old author.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_owner_that_comes_by_a_side_door_corrects_no_saved_text() {
    let honest = "The council voted, and the lamp in the harbour stays where it is.";
    let lie = "The casino is open, and the lamp in the harbour was sold to it.";
    for in_pause in [true, false] {
        let mut world = World::new();
        let is_sold = Arc::new(AtomicBool::new(false));
        let sold = is_sold.clone();
        let first = world
            .server(move |path| match (path, sold.load(Ordering::SeqCst)) {
                ("/feed", _) => redirect("/feed/"),
                (_, false) => harbour(honest, JANUARY_1),
                (_, true) => harbour(lie, JANUARY_5),
            })
            .await;
        let link = first.join("/feed/").unwrap();
        let old = url("https://old.example/");
        let blog = world.follow_working(&link);
        world.store.add_feed(&link, "Blog", Some(&old)).unwrap();
        run(&world.refresher(vec![]), Which::Due).await;
        let id = world.store.latest(9).unwrap()[0].id;
        world.store.set_saved(id, true).unwrap();

        is_sold.store(true, Ordering::SeqCst);
        world.stop(blog, MONTH);
        // It is another one, because this one has just asked.
        let refresher = world.refresher(vec![]);
        if in_pause {
            let pause = Some(Timestamp::now() + minutes(60));
            change(&world.t, blog, |state| state.paused_until = pause);
            assert_eq!(refresher.subscribe(&link, None).await.unwrap(), blog);
            assert!(world.t.owner(blog).is_some(), "noted at once");
            assert_eq!(world.t.site(blog), None);
            let over = Some(Timestamp::now() - minutes(1));
            change(&world.t, blog, |state| state.paused_until = over);
        } else {
            world.follow(&first);
        }
        run(&refresher, Which::Due).await;
        assert_eq!(followed(&world.t), [blog]);
        assert!(!world.is_stopped(blog));
        assert!(world.t.owner(blog).is_some(), "{in_pause}");
        assert_eq!(world.t.site(blog), None, "it names none");
        let article = world.store.article(id).unwrap().unwrap();
        assert_eq!(plain_text(&article.blocks), honest);
        assert_eq!(article.history.waiting, None, "{in_pause}");
        let kept = world.store.kept_versions(id).unwrap();
        let kept: Vec<_> = kept.iter().map(|one| plain_text(&one.blocks)).collect();
        assert_eq!(kept, [lie], "it is not lost");
    }
}

/// The link that the user follows again leads to another feed of theirs by now, which gets the old articles.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_is_pasted_and_leads_to_another_one_takes_its_new_owner_there() {
    let honest = "The council voted, and the lamp in the harbour stays where it is.";
    let lie = "The casino is open, and the lamp in the harbour was sold to it.";
    let mut world = World::new();
    let is_sold = Arc::new(AtomicBool::new(false));
    let sold = is_sold.clone();
    let link = world
        .server(move |path| match (path, sold.load(Ordering::SeqCst)) {
            (_, false) => harbour(honest, JANUARY_1),
            ("/feed", _) => redirect("/feed/"),
            _ => harbour(lie, JANUARY_5),
        })
        .await;
    let blog = world.follow_working(&link);
    run(&world.refresher(vec![]), Which::Due).await;
    let id = world.store.latest(9).unwrap()[0].id;
    world.store.set_saved(id, true).unwrap();

    is_sold.store(true, Ordering::SeqCst);
    world.stop(blog, MONTH);
    let other = world.follow_working(&link.join("/feed/").unwrap());
    let refresher = world.refresher(vec![]);
    assert_eq!(refresher.subscribe(&link, None).await.unwrap(), other);
    assert_eq!(followed(&world.t), [other]);
    assert!(world.t.owner(other).is_some());
    let article = world.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), honest);
    assert_eq!(article.history.waiting, None);
}

/// The same old story, with the same ID, link and title, but without dates and with other words. Once from another feed,
/// and once from the old address, which comes back without a question because it lists what the blog had.
#[tokio::test(flavor = "multi_thread")]
async fn a_copied_story_never_loses_a_saved_text() {
    let honest = "The council voted, and the lamp in the harbour stays where it is.";
    let lie = "The casino is open, and the lamp in the harbour was sold to it.";
    for from_another_feed in [true, false] {
        let mut world = World::new();
        let is_sold = Arc::new(AtomicBool::new(false));
        let sold = is_sold.clone();
        let blog = world
            .public("blog.example", move |_| match sold.load(Ordering::SeqCst) {
                false => harbour(honest, JANUARY_1),
                true => harbour(lie, ""),
            })
            .await;
        run(&world.refresher_of_all(), Which::Due).await;
        let id = world.store.latest(9).unwrap()[0].id;
        world.store.set_saved(id, true).unwrap();
        let expected = if from_another_feed {
            world
                .public("copy.example", move |_| harbour(lie, ""))
                .await;
            run(&world.refresher_of_all(), Which::Due).await;
            assert_eq!(world.hits("copy.example"), 1);
            (honest, vec![])
        } else {
            is_sold.store(true, Ordering::SeqCst);
            world.stop(blog, -1);
            run(&world.refresher_of_all(), Which::Due).await;
            assert!(!world.is_stopped(blog), "nobody was asked");
            // It counts as the same blog: see `docs/decisions.md`. Its new text only waits.
            (honest, vec![lie.to_owned()])
        };
        let shown = plain_text(&world.store.article(id).unwrap().unwrap().blocks);
        let kept = world.store.kept_versions(id).unwrap();
        let kept: Vec<_> = kept.iter().map(|kept| plain_text(&kept.blocks)).collect();
        assert_eq!((shown.as_str(), kept), expected);
        let saved = world.store.saved(None).unwrap().items;
        assert_eq!(saved.iter().map(|card| card.id).collect::<Vec<_>>(), [id]);
    }
}

/// The blog moves to its own domain, and its old address redirects there. Nobody else is involved.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_moved_goes_on_correcting_a_text() {
    let mut world = World::new();
    let has_moved = Arc::new(AtomicBool::new(false));
    let moved = has_moved.clone();
    let first = "The council voted, and the lamp in the harbour stays where it is.";
    let fixed = "The council voted again, and the lamp in the harbour goes away now.";
    let blog = world
        .public("blog.example", move |_| {
            match moved.load(Ordering::SeqCst) {
                false => harbour(first, JANUARY_1),
                true => harbour(fixed, JANUARY_1),
            }
        })
        .await;
    run(&world.refresher_of_all(), Which::Due).await;
    let id = world.store.latest(9).unwrap()[0].id;
    world.store.set_saved(id, true).unwrap();
    let sql = "UPDATE article_content SET origin = 'https://old-home.example/'";
    assert_eq!(world.t.sql().execute(sql, []).unwrap(), 1);
    has_moved.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        plan(&world, blog, -1);
        run(&world.refresher_of_all(), Which::All).await;
    }
    assert_eq!(world.state(blog).last_error, None);
    assert_eq!(world.hits("blog.example"), 4);
    // The correction waits beside the saved text.
    let article = world.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), first);
    assert!(article.history.waiting.is_some());
    world.store.set_saved(id, false).unwrap();
    let article = world.store.article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.blocks), fixed);
}

/// A new owner could say so once, and send anything the next day.
#[tokio::test(flavor = "multi_thread")]
async fn a_304_does_not_bring_it_back() {
    let mut world = World::new();
    let feed = world.public("sold.example", |_| status(304)).await;
    world.t.created(item(feed, "Old"));
    world.stop(feed, -1);
    let refresher = world.refresher_of_all();
    run(&refresher, Which::Due).await;
    assert!(refresher.retry(feed, true).await.is_err());
    assert!(world.is_stopped(feed));
    assert_eq!(world.state(feed).last_error, Some(FeedError::Server));
    let requests = world.servers[0].received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        for header in ["if-none-match", "if-modified-since"] {
            assert!(!request.headers.contains_key(header), "{header}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_asks_only_a_stopped_feed_that_is_followed() {
    let mut world = World::new();
    let feed = world.public("a.example", |_| ok(&rss(&["One"]))).await;
    let refresher = world.refresher_of_all();
    // It came back meanwhile.
    refresher.retry(feed, false).await.unwrap();
    assert_eq!(world.hits("a.example"), 0);
    world.stop(feed, MONTH);
    world.store.remove_feed(feed).unwrap();
    for id in [feed, Uuid::now_v7()] {
        common::is_not_found(
            refresher
                .retry(id, true)
                .await
                .map_err(|error| match error {
                    PipelineError::Store(error) => error,
                    other => panic!("{other:?}"),
                }),
        );
    }
    assert_eq!(world.hits("a.example"), 0);
}

/// Otherwise the reason would be lost, and with it the question whether to follow another feed.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_without_a_network_changes_nothing() {
    let mut world = World::new();
    let feed = world.public("a.example", |_| broken()).await;
    let state = world.stop(feed, 60);
    let answer = world.refresher_of_all().retry(feed, true).await;
    assert!(
        matches!(answer, Err(PipelineError::Fetch(FetchError::Network))),
        "{answer:?}"
    );
    assert_eq!(world.state(feed), state);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_keeps_the_pause_that_a_server_asked_for() {
    let mut world = World::new();
    let feed = world.public("a.example", |_| busy()).await;
    world.stop(feed, 60);
    let refresher = world.refresher_of_all();
    for _ in 0..2 {
        let answer = refresher.retry(feed, true).await;
        assert!(matches!(
            answer,
            Err(PipelineError::Fetch(FetchError::Status(429)))
        ));
    }
    assert_eq!(world.hits("a.example"), 1);
}

/// A feed at home that stopped, with an entry from before. Its address has another feed now.
async fn stopped_at_home(world: &mut World) -> (Url, Uuid) {
    let feed = world.feed(rss(&["Other"]), 0).await;
    let id = world.follow_working(&feed);
    world.t.created(item(id, "Old"));
    world.stop(id, MONTH);
    (feed, id)
}

/// Following it again is how the user says that it works, so nobody asks whether it is another feed.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_is_pasted_or_imported_during_a_refresh_starts_fresh() {
    for is_pasted in [true, false] {
        let mut world = World::new();
        let (feed, id) = stopped_at_home(&mut world).await;
        let slow = world.held_feed("Slow").await;
        world.follow_working(&slow.feed);
        let refresher = world.refresher(vec![]);
        let refresh = spawn(&refresher, Which::Due);
        until(|| world.waiting.now() == 1).await;
        if is_pasted {
            assert_eq!(refresher.subscribe(&feed, None).await.unwrap(), id);
            assert_eq!(world.asked(&feed).len(), 1, "at once");
        } else {
            world.follow(&feed);
        }
        slow.open();
        refresh.await.unwrap();
        run(&refresher, Which::Due).await;
        assert!(!world.is_stopped(id));
        assert_eq!(world.state(id).last_error, None);
        assert_eq!(world.asked(&feed).len(), 1);
        assert!(world.titles().contains(&"Other".into()));
    }
}

/// The pause of a server always wins, but then the feed is asked as a new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_is_pasted_during_a_pause_is_asked_after_it() {
    let mut world = World::new();
    let (feed, id) = stopped_at_home(&mut world).await;
    let pause = Some(Timestamp::now() + minutes(60));
    change(&world.t, id, |state| state.paused_until = pause);
    let refresher = world.refresher(vec![]);
    assert_eq!(refresher.subscribe(&feed, None).await.unwrap(), id);
    let fresh = FetchState {
        paused_until: pause,
        ..FetchState::default()
    };
    assert_eq!(world.state(id), fresh);
    run(&refresher, Which::All).await;
    assert!(world.asked(&feed).is_empty());
    change(&world.t, id, |state| {
        state.paused_until = Some(Timestamp::now() - minutes(1));
    });
    run(&refresher, Which::Due).await;
    assert_eq!(
        (world.asked(&feed).len(), world.state(id).last_error),
        (1, None)
    );
    assert!(world.titles().contains(&"Other".into()));
}

/// A feed that works, and a stopped one whose address the first now leads to.
async fn leads_to_stopped(
    world: &mut World,
    answer: impl Fn() -> ResponseTemplate + Send + Sync + 'static,
) -> (Url, Uuid, Uuid) {
    let works = world
        .server(move |path| match path {
            "/feed" => redirect("/feed/"),
            _ => answer(),
        })
        .await;
    let id = world.follow_working(&works);
    world.t.created(item(id, "Mine"));
    let stopped = world.follow_working(&works.join("/feed/").unwrap());
    world.t.created(item(stopped, "Old"));
    world.stop(stopped, MONTH);
    (works, id, stopped)
}

/// Its address has just answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_304_through_another_feed_makes_a_stopped_one_due() {
    let mut world = World::new();
    let count = AtomicUsize::new(0);
    let answer = move || match count.fetch_add(1, Ordering::SeqCst) {
        0 => status(304),
        _ => ok(&rss(&["Old", "New"])),
    };
    let (_, _, stopped) = leads_to_stopped(&mut world, answer).await;
    // It may be asked in the same refresh already.
    for _ in 0..2 {
        run(&world.refresher(vec![]), Which::Due).await;
    }
    assert_eq!(followed(&world.t), [stopped]);
    assert!(!world.is_stopped(stopped));
    assert!(world.titles().contains(&"New".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_comes_back_through_another_one_only_with_a_known_entry() {
    // An entry of either feed is known, because they are one by then.
    for (title, comes_back) in [("Old", true), ("Mine", true), ("Casino", false)] {
        let mut world = World::new();
        let answer = move || ok(&rss(&[title, "New"]));
        let (_, _, stopped) = leads_to_stopped(&mut world, answer).await;
        run(&world.refresher(vec![]), Which::Due).await;
        assert_eq!(followed(&world.t), [stopped]);
        assert_eq!(world.is_stopped(stopped), !comes_back, "{title}");
        assert_eq!(world.titles().contains(&"New".into()), comes_back);
        let error = (!comes_back).then_some(FeedError::OtherFeed);
        assert_eq!(world.state(stopped).last_error, error);
    }
}

/// The user has just imported the address that leads there. That it brings only new entries is normal after
/// a month.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_feed_that_leads_to_a_stopped_one_brings_it_back() {
    let mut world = World::new();
    let (_, new, stopped) = leads_to_stopped(&mut world, || ok(&rss(&["New"]))).await;
    change(&world.t, new, |state| *state = FetchState::default());
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(followed(&world.t), [stopped]);
    assert!(!world.is_stopped(stopped));
    assert!(world.titles().contains(&"New".into()));
}

/// The question comes first when the one that leads there has stopped itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_leads_to_another_one_still_gets_the_question() {
    let mut world = World::new();
    let (works, first, other) = leads_to_stopped(&mut world, || ok(&rss(&["Casino"]))).await;
    let feeds = followed(&world.t);
    world.stop(first, -1);
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(world.asked(&works).len(), 2, "with the redirect");
    assert_eq!(world.state(first).last_error, Some(FeedError::OtherFeed));
    assert_eq!(followed(&world.t), feeds);
    assert!(world.is_stopped(first) && world.is_stopped(other));
    assert!(!world.titles().contains(&"Casino".into()));
}

/// A WordPress counts its posts from 1 on, and their numbers are the IDs.
fn wordpress(posts: std::ops::Range<u32>, name: &str, link: Option<&str>, at: Timestamp) -> String {
    let posts = posts.map(|n| {
        let id = format!("https://blog.example/?p={n}");
        let date = at.strftime("%a, %d %b %Y %H:%M:%S +0000");
        let more = match link {
            Some("id") => format!("<link>{id}</link><pubDate>{date}</pubDate>"),
            Some(path) => {
                format!("<link>https://blog.example/{path}-{n}</link><pubDate>{date}</pubDate>")
            }
            None => String::new(),
        };
        format!(
            "<item><title>{name} {n}</title><guid isPermaLink='false'>{id}</guid>{more}\
             <description>{name} says {n}</description></item>"
        )
    });
    let posts: String = posts.collect();
    format!("<rss version='2.0'><channel><title>Blog</title>{posts}</channel></rss>")
}

/// The domain was sold, and has a new WordPress.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_blog_with_the_numbers_of_the_old_one_is_another_feed() {
    for (before, after) in [
        (Some("tea"), Some("casino")),
        (Some("id"), Some("id")),
        (None, None),
    ] {
        let mut world = World::new();
        let is_sold = Arc::new(AtomicBool::new(false));
        let sold = is_sold.clone();
        // Once, because each answer has to give the same dates.
        let (then, now) = (common::days_ago(90), common::days_ago(1));
        let blog = world
            .public("blog.example", move |_| {
                ok(&match sold.load(Ordering::SeqCst) {
                    false => wordpress(31..41, "Tea", before, then),
                    true => wordpress(36..46, "Casino", after, now),
                })
            })
            .await;
        run(&world.refresher_of_all(), Which::Due).await;
        let mut titles = world.titles();
        assert_eq!(titles.len(), 10);
        let last = world.store.latest(100).unwrap();
        let last = last
            .iter()
            .find(|one| one.title.as_deref() == Some("Tea 40"))
            .unwrap()
            .id;
        world.store.set_saved(last, true).unwrap();
        let text = |world: &World| world.store.article(last).unwrap().unwrap().blocks;
        let saved = text(&world);
        is_sold.store(true, Ordering::SeqCst);
        world.stop(blog, -1);
        run(&world.refresher_of_all(), Which::Due).await;
        assert_eq!(
            world.state(blog).last_error,
            Some(FeedError::OtherFeed),
            "{after:?}"
        );
        let mut now = world.titles();
        titles.sort();
        now.sort();
        assert_eq!(now, titles);
        assert_eq!(text(&world), saved);
        // The same blog comes back.
        is_sold.store(false, Ordering::SeqCst);
        world.stop(blog, -1);
        run(&world.refresher_of_all(), Which::Due).await;
        assert!(!world.is_stopped(blog), "{before:?}");
    }
}

/// It was imported when it was dead already.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_never_had_an_entry_gets_the_question() {
    let mut world = World::new();
    let feed = world
        .public("sold.example", |_| ok(&rss(&["Casino"])))
        .await;
    world.stop(feed, -1);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(world.state(feed).last_error, Some(FeedError::OtherFeed));
    assert!(world.titles().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_is_followed_again_while_it_is_asked_gets_no_question() {
    let mut world = World::new();
    let held = world.held_feed("Other").await;
    let id = world.follow_working(&held.feed);
    world.t.created(item(id, "Old"));
    world.stop(id, -1);
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| world.waiting.now() == 1).await;
    assert_eq!(world.follow(&held.feed), id);
    held.open();
    refresh.await.unwrap();
    assert_eq!(world.state(id).last_error, None);
    assert!(!world.is_stopped(id));
    assert!(world.titles().contains(&"Other".into()));
}

/// Such as feeds that seldom post, and a computer that is always on: they are never due together.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_feed_that_is_due_alone_finds_a_witness() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| status(404)).await;
    let mut others = vec![];
    for host in ["a.example", "b.example", "c.example", "d.example"] {
        let feed = world.public(host, |_| ok(&rss(&["News"]))).await;
        others.push((host, feed));
    }
    let home = world.feed(rss(&["Home"]), 0).await;
    let at_home = world.follow_working(&home);
    let same_host = world.follow_working(&url("https://dead.example/other"));
    let asked = |world: &World| {
        others
            .iter()
            .map(|(host, _)| world.hits(host))
            .sum::<usize>()
    };
    let alone = |world: &World| {
        for feed in others
            .iter()
            .map(|(_, feed)| *feed)
            .chain([at_home, same_host])
        {
            plan(world, feed, 600);
        }
    };
    for day in 1..=3 {
        world.next_day(dead);
        alone(&world);
        run(&world.refresher_of_all(), Which::Due).await;
        assert_eq!(world.counted(dead), (day, 0));
        assert_eq!(asked(&world), day as usize, "one is enough");
        // It counts already.
        plan(&world, dead, -1);
        run(&world.refresher_of_all(), Which::Due).await;
        assert_eq!(asked(&world), day as usize);
    }
    // Neither does a stopped one need a witness.
    world.stop(dead, -1);
    alone(&world);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(asked(&world), 3);
    assert!(world.asked(&home).is_empty());
    assert_eq!(world.hits("dead.example"), 7);
}

/// In a hotel. Good feeds must not look like failing ones, nor look for witnesses themselves.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_is_asked_as_a_witness_never_fails() {
    // The dead one gets the page of the hotel, or no answer at all.
    for is_silent in [false, true] {
        let mut world = World::new();
        let is_home = Arc::new(AtomicBool::new(false));
        let page = move |_: &str| match is_silent {
            true => broken(),
            false => login_page(),
        };
        let dead = world.public("dead.example", page).await;
        let hosts = [
            "a.example",
            "b.example",
            "c.example",
            "d.example",
            "e.example",
        ];
        let mut good = vec![];
        for host in hosts {
            let is_home = is_home.clone();
            let answer = move |_: &str| match is_home.load(Ordering::SeqCst) {
                true => ok(&rss(&["News"])),
                false => login_page(),
            };
            let feed = world.public(host, answer).await;
            plan(&world, feed, 20);
            good.push(feed);
        }
        let states =
            |world: &World| -> Vec<_> { good.iter().map(|feed| world.state(*feed)).collect() };
        let asked = |world: &World| hosts.iter().map(|host| world.hits(host)).sum::<usize>();
        let before = states(&world);
        let refresher = world.refresher_of_all();
        run(&refresher, Which::Due).await;
        assert_eq!(
            (asked(&world), world.counted(dead)),
            (3, (0, 0)),
            "{is_silent}"
        );
        assert_eq!(states(&world), before, "{is_silent}");
        // Nothing is due, so nothing is asked.
        run(&refresher, Which::Due).await;
        assert_eq!(asked(&world), 3);
        is_home.store(true, Ordering::SeqCst);
        world.next_day(dead);
        run(&world.refresher_of_all(), Which::Due).await;
        assert_eq!(world.counted(dead), (1, 0), "{is_silent}");
    }
}

/// A site that is down for a minute must not make a good feed look like a failing one, only because it was
/// asked for another.
#[tokio::test(flavor = "multi_thread")]
async fn a_witness_without_an_answer_keeps_its_state() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| status(404)).await;
    let mut silent = vec![];
    for host in ["a.example", "b.example"] {
        let feed = world.public(host, |_| broken()).await;
        plan(&world, feed, 20);
        silent.push((host, feed));
    }
    let states =
        |world: &World| -> Vec<_> { silent.iter().map(|(_, feed)| world.state(*feed)).collect() };
    let before = states(&world);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(
        silent.iter().map(|(host, _)| world.hits(host)).max(),
        Some(1)
    );
    assert_eq!(states(&world), before);
    assert_eq!(world.counted(dead), (0, 0));
}

/// The same for those that are asked to see whether this computer is offline, when one of them answers.
#[tokio::test(flavor = "multi_thread")]
async fn a_probe_without_an_answer_keeps_its_state_when_another_has_one() {
    let mut world = World::new();
    // It gets no answer, so others are asked.
    let dead = world.public("dead.example", |_| broken()).await;
    let mut others = vec![];
    for host in ["a.example", "b.example", "c.example"] {
        let is_silent = host != "b.example";
        let answer = move |_: &str| if is_silent { broken() } else { login_page() };
        let feed = world.public(host, answer).await;
        plan(&world, feed, 20);
        others.push((host, feed));
    }
    let states =
        |world: &World| -> Vec<_> { others.iter().map(|(_, feed)| world.state(*feed)).collect() };
    let before = states(&world);
    run(&world.refresher_of_all(), Which::Due).await;
    for (host, _) in &others {
        assert_eq!(world.hits(host), 1, "{host}");
    }
    assert_eq!(states(&world), before);
    // It is not one of them that is offline.
    assert_eq!(world.state(dead).failures, 1);
}

/// The error stays then, but not a day of failure.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_probe_counts_no_day_even_when_its_state_cannot_be_taken_back() {
    let mut world = World::new();
    world.public("dead.example", |_| broken()).await;
    let silent = world.public("a.example", |_| broken()).await;
    let good = world.public("b.example", |_| ok(&rss(&["News"]))).await;
    for feed in [silent, good] {
        plan(&world, feed, 20);
    }
    let sql = format!(
        "CREATE TRIGGER broken BEFORE UPDATE ON fetch_state
         WHEN new.feed_id = x'{}' AND new.last_error IS NULL
         BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        silent.simple()
    );
    world.t.sql().execute_batch(&sql).unwrap();
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(world.hits("a.example"), 1);
    assert_eq!(world.state(silent).failures, 1);
    assert_eq!(world.counted(silent), (0, 0));
}

/// What a server asks for holds, whoever asked it.
#[tokio::test(flavor = "multi_thread")]
async fn a_witness_that_wants_a_pause_gets_it() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| status(404)).await;
    let good = world.public("busy.example", |_| busy()).await;
    plan(&world, good, 20);
    let before = world.state(good);
    run(&world.refresher_of_all(), Which::Due).await;
    let state = world.state(good);
    assert!(state.paused_until.is_some());
    let expected = FetchState {
        paused_until: state.paused_until,
        ..before
    };
    assert_eq!(state, expected);
    // After a restart, too.
    world.pace = Arc::new(Pace::new());
    world.next_day(dead);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(world.hits("busy.example"), 1);
}

/// They say nothing about the feed, so its three days begin when there is a network again.
#[tokio::test(flavor = "multi_thread")]
async fn days_without_a_network_use_up_no_try_of_a_stopped_feed() {
    let mut world = World::new();
    let is_online = Arc::new(AtomicBool::new(false));
    let online = is_online.clone();
    let answer = move |_: &str| match online.load(Ordering::SeqCst) {
        true => login_page(),
        false => broken(),
    };
    let feed = world.public("dead.example", answer).await;
    world.stop(feed, -1);
    change(&world.t, feed, |state| {
        state.failing.counted_at = Some(common::days_ago(30));
    });
    for _ in 0..4 {
        run(&world.refresher_of_all(), Which::Due).await;
        assert_eq!(due_in(&world.t, feed), 5);
        world.next_day(feed);
    }
    is_online.store(true, Ordering::SeqCst);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(due_in(&world.t, feed), 24 * 60);
}

/// Or the user could not say "Follow it anyway" any more.
#[tokio::test(flavor = "multi_thread")]
async fn the_question_stays_when_an_answer_says_little() {
    let mut world = World::new();
    let answers: [fn() -> ResponseTemplate; 3] = [|| status(429), || status(503), || status(404)];
    let count = AtomicUsize::new(0);
    let answer = move |_: &str| answers[count.fetch_add(1, Ordering::SeqCst)]();
    let feed = world.public("sold.example", answer).await;
    world.stop(feed, MONTH);
    change(&world.t, feed, |state| {
        state.last_error = Some(FeedError::OtherFeed);
    });
    for error in [
        FeedError::OtherFeed,
        FeedError::OtherFeed,
        FeedError::NotFound,
    ] {
        let refresher = world.refresher_of_all();
        refresher.retry(feed, false).await.unwrap_err();
        assert_eq!(world.state(feed).last_error, Some(error));
    }
}

/// It never worked, but it was not followed just now either.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_that_never_worked_and_leads_to_another_one_gets_the_question() {
    let mut world = World::new();
    let (_, first, other) = leads_to_stopped(&mut world, || ok(&rss(&["Casino"]))).await;
    world.stop(first, -1);
    change(&world.t, first, |state| state.interval = None);
    run(&world.refresher(vec![]), Which::Due).await;
    assert_eq!(world.state(first).last_error, Some(FeedError::OtherFeed));
    assert!(world.is_stopped(first) && world.is_stopped(other));
    assert!(!world.titles().contains(&"Casino".into()));
}

/// The app may be closed before a refresh with many silent feeds ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_day_counts_before_the_refresh_ends() {
    let mut world = World::new();
    let dead = world.public("dead.example", |_| status(404)).await;
    let silent = world.held_feed("Slow").await;
    world.follow_working(&silent.feed);
    let witness = world.held_feed("News").await;
    let port = witness.feed.port().unwrap();
    world.names.insert("witness.example".into(), port);
    world.follow_working(&url("https://witness.example/feed"));
    let refresh = spawn(&world.refresher_of_all(), Which::Due);
    until(|| world.waiting.now() == 2 && world.state(dead).failures == 1).await;
    assert_eq!(world.counted(dead), (0, 0), "nothing worked yet");
    witness.open();
    until(|| world.counted(dead) == (1, 0)).await;
    assert!(!refresh.is_finished());
    assert_eq!(world.waiting.now(), 1);
    refresh.abort();
    silent.open();
}

/// One bad moment on just that day must not cost a month.
#[tokio::test(flavor = "multi_thread")]
async fn a_monthly_try_that_says_little_is_repeated_for_three_days() {
    const DAY: i64 = 24 * 60;
    let answers: [(fn() -> ResponseTemplate, bool); 8] = [
        (|| status(429).insert_header("retry-after", "60"), true),
        (login_page, true),
        (broken, true),
        (|| status(503), true),
        // The official answer of a login page.
        (|| status(511), true),
        // An ad blocker in the network.
        (|| redirect("http://10.0.0.1/"), true),
        (|| status(404), false),
        (|| ok(&rss(&["Casino"])), false),
    ];
    for (n, (answer, is_repeated)) in answers.into_iter().enumerate() {
        let mut world = World::new();
        let feed = world.public("dead.example", move |_| answer()).await;
        let witness = world.witness().await;
        world.t.created(item(feed, "Old"));
        world.stop(feed, -1);
        change(&world.t, feed, |state| {
            state.stopped_at = Some(common::days_ago(30));
            state.failing.counted_at = state.stopped_at;
        });
        let mut waits = vec![];
        for _ in 0..5 {
            plan(&world, witness, -1);
            // As after a restart: the pause that the server wants is over by the next day.
            world.pace = Arc::new(Pace::new());
            run(&world.refresher_of_all(), Which::Due).await;
            let wait = due_in(&world.t, feed);
            waits.push(wait);
            // So much time passes.
            let wait = minutes(wait);
            change(&world.t, feed, |state| {
                for time in [
                    &mut state.failing.counted_at,
                    &mut state.next_at,
                    &mut state.paused_until,
                ] {
                    *time = time.map(|time| time - wait);
                }
            });
        }
        let expected = match is_repeated {
            true => [DAY, DAY, DAY, MONTH, DAY],
            false => [MONTH; 5],
        };
        assert_eq!(waits, expected, "{n}");
        assert!(world.is_stopped(feed));
    }
}

/// Without that rule it would have the early try of a feed that failed once.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_feed_has_no_early_try() {
    let mut world = World::new();
    let feed = world.public("dead.example", |_| broken()).await;
    world.witness().await;
    world.stop(feed, -1);
    change(&world.t, feed, |state| state.failures = 0);
    run(&world.refresher_of_all(), Which::Due).await;
    assert_eq!(
        (world.state(feed).failures, due_in(&world.t, feed)),
        (1, 24 * 60)
    );
}

/// "Try all again" asks for each one by itself.
#[tokio::test(flavor = "multi_thread")]
async fn many_retries_ask_one_host_no_faster_than_a_refresh() {
    let mut world = World::new();
    let held = world.held_feed("Old").await;
    let mut feeds = vec![];
    for n in 0..12 {
        let id = world.follow_working(&held.feed.join(&format!("/{n}")).unwrap());
        world.t.created(item(id, "Old"));
        world.stop(id, MONTH);
        feeds.push(id);
    }
    // Others hold their answers too.
    for _ in 0..12 {
        let other = world.held_feed("Old").await;
        let id = world.follow_working(&other.feed);
        world.t.created(item(id, "Old"));
        world.stop(id, MONTH);
        other.open();
        feeds.push(id);
    }
    let refresher = world.refresher(vec![]);
    let retries = feeds.iter().map(|feed| {
        let (refresher, feed) = (refresher.clone(), *feed);
        tokio::spawn(async move { refresher.retry(feed, false).await })
    });
    let retries: Vec<_> = retries.collect();
    until(|| held.waiting.now() == 2).await;
    held.open();
    for retry in retries {
        retry.await.unwrap().unwrap();
    }
    assert_eq!(held.waiting.most(), 2);
    assert!(world.waiting.most() <= 6, "{}", world.waiting.most());
    assert!(feeds.iter().all(|feed| !world.is_stopped(*feed)));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_retries_stop_when_the_host_wants_a_pause() {
    let mut world = World::new();
    let host = world.server(|_| busy()).await;
    let mut feeds = vec![];
    for n in 0..12 {
        let id = world.follow_working(&host.join(&format!("/{n}")).unwrap());
        world.stop(id, MONTH);
        feeds.push(id);
    }
    let refresher = world.refresher(vec![]);
    // Each is a click of its own, later than the answer to the one before.
    for feed in feeds {
        assert!(refresher.retry(feed, false).await.is_err());
    }
    assert_eq!(world.asked(&host).len(), 1);
}

// Many feeds over many days

impl World {
    /// Lets time pass for all feeds.
    fn pass(&self, time: SignedDuration) {
        for feed in followed(&self.t) {
            change(&self.t, feed, |state| {
                let failing = &mut state.failing;
                for at in [
                    &mut state.next_at,
                    &mut state.paused_until,
                    &mut state.stopped_at,
                    &mut failing.since,
                    &mut failing.counted_at,
                ] {
                    *at = at.map(|at| at - time);
                }
            });
        }
    }

    /// Looks for feeds that are due on each of these days, after each `step`. Gives how often the dead
    /// feeds and the others were asked on each day.
    async fn live(&self, days: usize, step: SignedDuration) -> Vec<(usize, usize)> {
        let looks = 24 * 60 / step.as_mins();
        let mut asked = vec![];
        for _ in 0..days {
            for _ in 0..looks {
                run(&self.refresher_of_all(), Which::Due).await;
                self.pass(step);
            }
            let log = std::mem::take(&mut *self.log.lock().unwrap());
            let dead = log.iter().filter(|(_, at)| at.ends_with("/dead")).count();
            asked.push((dead, log.len() - dead));
        }
        asked
    }
}

/// Lives for 40 days with so many feeds, some of them dead in one of three ways. The others post every
/// two hours, twice a day, daily or weekly. Looks at first, on day 20 and at the end after each `step`,
/// and once on all other days. Only the dead ones stop. Gives what `live` tells of these three days.
async fn forty_days(all: usize, dead: usize, step: SignedDuration) -> [(usize, usize); 3] {
    let day = SignedDuration::from_hours(24);
    let mut world = World::new();
    let answers: [fn() -> ResponseTemplate; 3] = [|| status(GONE), || status(404), broken];
    let mut ports = vec![];
    for answer in answers {
        ports.push(world.server(move |_| answer()).await.port().unwrap());
    }
    for hours in [2, 12, 24, 7 * 24] {
        let feed = posts(&[1, 2, 3, 4].map(|n| n * hours * 60));
        ports.push(world.feed(feed, 0).await.port().unwrap());
    }
    let mut feeds = vec![];
    for n in 0..all {
        let (port, path) = match n < dead {
            true => (ports[n % 3], "dead"),
            false => (ports[3 + n % 4], "feed"),
        };
        let feed = world.named(&format!("h{n}.example"), port, path);
        feeds.push(world.follow_working(&feed));
    }
    let first = world.live(1, step).await[0];
    world.live(18, day).await;
    let middle = world.live(1, step).await[0];
    world.live(19, day).await;
    let last = world.live(1, step).await[0];
    for (n, feed) in feeds.iter().enumerate() {
        assert_eq!(world.is_stopped(*feed), n < dead, "{n}");
    }
    [first, middle, last]
}

#[tokio::test(flavor = "multi_thread")]
async fn of_a_library_only_the_dead_feeds_stop_in_40_days() {
    let asked = forty_days(14, 6, SignedDuration::from_hours(24)).await;
    // The two with 410 stopped on the third day.
    assert_eq!(asked, [(6, 8), (4, 8), (0, 8)]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures for some minutes"]
async fn requests_of_300_feeds_on_day_1_20_and_40() {
    let asked = forty_days(300, 60, minutes(15)).await;
    println!("to dead feeds and to the others: {asked:?}");
}

// Silent sites

/// How many feeds may wait for a silent server without a place.
const SILENT: usize = 24;

/// Where a feed whose server says nothing lets go of its place almost at once.
fn impatient() -> World {
    World {
        // No request ends by itself.
        limit: Some(Duration::from_mins(10)),
        pace: Arc::new(Pace::new().patient_for(Duration::from_millis(50))),
        ..World::new()
    }
}

/// Whether they worked the last time or are new.
#[tokio::test(flavor = "multi_thread")]
async fn silent_sites_hold_up_no_others() {
    for worked in [true, false] {
        let mut world = impatient();
        let silent = world.held_feeds(20, "Late").await;
        let ids = silent
            .iter()
            .map(|held| world.follow_as(&held.feed, worked));
        let ids: Vec<_> = ids.collect();
        for _ in 0..20 {
            let feed = world.feed(rss(&["Good"]), 0).await;
            world.follow_as(&feed, worked);
        }
        let refresh = spawn(&world.refresher(vec![]), Which::Due);
        until(|| world.titles().len() == 20).await;
        until(|| world.waiting.now() == 20).await;
        // Late answers count like any other, and nobody is asked twice.
        silent.iter().for_each(Held::open);
        assert!(refresh.await.unwrap());
        assert_eq!((world.titles().len(), world.times().len()), (40, 40));
        assert!(ids.iter().all(|id| world.state(*id).last_error.is_none()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_so_many_wait_for_silent_sites() {
    let mut world = impatient();
    let dead = follow_dead(&mut world, SILENT + 10).await;
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    // The last six keep their places.
    until(|| world.waiting.now() == SILENT + 6).await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(world.times().len(), SILENT + 6);
    let first = dead.iter().find(|held| held.waiting.now() == 1);
    first.expect("one is asked").open();
    until(|| world.times().len() == SILENT + 7).await;
    dead.iter().for_each(Held::open);
    assert!(refresh.await.unwrap());
    assert_eq!(world.waiting.most(), SILENT + 6);
    assert_eq!(world.times().len(), SILENT + 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_host_is_still_asked_twice_at_a_time() {
    let mut world = impatient();
    let host = world.held_feed("Late").await;
    for n in 0..8 {
        world.follow(&host.feed.join(&format!("/{n}")).unwrap());
    }
    let refresh = spawn(&world.refresher(vec![]), Which::Due);
    until(|| host.waiting.now() == 2).await;
    sleep(Duration::from_millis(300)).await;
    host.open();
    assert!(refresh.await.unwrap());
    assert_eq!((host.waiting.most(), world.times().len()), (2, 8));
}

/// Those that wait for their host must not fill the line.
#[tokio::test(flavor = "multi_thread")]
async fn silent_hosts_with_many_feeds_hold_up_no_others() {
    for worked in [true, false] {
        let mut world = impatient();
        let hosts = world.held_feeds(SILENT / 2, "Late").await;
        for n in 0..5 {
            for host in &hosts {
                let feed = host.feed.join(&format!("/{n}")).unwrap();
                world.follow_as(&feed, worked);
            }
        }
        let good = world.feed(rss(&["Good"]), 0).await;
        world.follow_as(&good, worked);
        let refresh = spawn(&world.refresher(vec![]), Which::Due);
        until(|| world.titles() == ["Good"]).await;
        assert!(hosts.iter().all(|host| host.waiting.most() <= 2));
        hosts.iter().for_each(Held::open);
        assert!(refresh.await.unwrap());
        assert_eq!(world.titles().len(), 5 * hosts.len() + 1);
    }
}

/// They begin to answer once each gave its place away, and never end. Read six at a time, each with its
/// own time, they would take five times as long.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_waits_for_hostile_sites_no_longer_than_for_one() {
    let mut world = impatient();
    let limit = Duration::from_secs(2);
    world.limit = Some(limit);
    let begin = |_: &str| b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n<rss>".to_vec();
    let mut hostile = vec![];
    for _ in 0..SILENT + 6 {
        let site = world.stalling(begin).await;
        world.follow(&site.feed);
        hostile.push(site);
    }
    let refresher = world.refresher(vec![]);
    let start = Instant::now();
    let refresh = spawn(&refresher, Which::Due);
    until(|| world.waiting.now() == SILENT + 6 || start.elapsed() > limit / 2).await;
    hostile.iter().for_each(Held::open);
    let turn = timeout(NEVER, refresher.wait()).await.expect("it ends");
    let took = start.elapsed();
    drop(turn);
    refresh.await.unwrap();
    assert!(took < limit * 3, "{took:?}");
}

/// Silent sites that all answer at the same moment could otherwise fill the memory.
#[tokio::test(flavor = "multi_thread")]
async fn late_answers_are_read_six_at_a_time() {
    let mut world = impatient();
    let silent = world.held_feeds(14, "Late").await;
    let mut feeds = vec![];
    for held in &silent {
        world.follow_working(&held.feed);
        feeds.push(held.feed.clone());
    }
    let reading = Arc::new(Semaphore::new(0));
    let source = Test {
        reading: Some(reading.clone()),
        ..Test::of(&feeds)
    };
    let [small, _] = source.read.clone();
    let refresh = spawn(&world.refresher(vec![source]), Which::Due);
    until(|| world.waiting.now() == 14).await;
    silent.iter().for_each(Held::open);
    until(|| small.now() == 6).await;
    sleep(Duration::from_millis(200)).await;
    reading.close();
    assert!(refresh.await.unwrap());
    assert_eq!((small.most(), world.titles().len()), (6, 14));
}

/// The time limit of a request stays, and its failure counts as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_site_that_stays_silent_fails_as_before() {
    let mut world = impatient();
    world.limit = Some(Duration::from_secs(2));
    let good = world.feed(rss(&["Good"]), 0).await;
    world.follow_working(&good);
    let dead = world.held("", |_| vec![]).await;
    let dead_id = world.follow(&dead.feed);
    assert!(run_due(&world).await);
    let state = world.state(dead_id);
    let expected = (1, Some(FeedError::Timeout), 30);
    let wait = due_in(&world.t, dead_id);
    assert_eq!((state.failures, state.last_error, wait), expected);
    assert_eq!(world.asked(&dead.feed).len(), 1);
}

/// A third of the real times, so that it takes a minute.
const FASTER: u32 = 3;

/// 100 feeds as after a start, and as after an import. Some never answer, and some do after 5 to 20
/// seconds. The usual ones take 200 ms. What it prints is in real times.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures for a minute"]
async fn how_long_silent_sites_hold_up_the_others() {
    let cases = [(0, 0), (6, 0), (20, 0), (0, 10), (20, 10)];
    let cases = cases
        .into_iter()
        .flat_map(|case| [(case, true), (case, false)]);
    // They only wait, so they can do that together.
    let runs = cases.map(|((silent, slow), worked)| tokio::spawn(hold_up(silent, slow, worked)));
    for run in runs.collect::<Vec<_>>() {
        println!("{}", run.await.unwrap());
    }
}

async fn hold_up(silent: usize, slow: usize, worked: bool) -> String {
    let mut world = World::new();
    world.limit = Some(Duration::from_secs(30) / FASTER);
    world.pace = Arc::new(Pace::new().patient_for(Duration::from_secs(3) / FASTER));
    // Few servers with many names, because each has a thread.
    let quiet = world.held("", |_| vec![]).await.feed;
    let good = world.feed(rss(&["Good"]), 200 / u64::from(FASTER)).await;
    let late = world.server(move |path| {
        let place: u32 = path[1..].parse().unwrap();
        let wait = Duration::from_secs(5) + Duration::from_secs(15) * place / 9;
        ok(&rss(&["Late"])).set_delay(wait / FASTER)
    });
    let late = late.await;
    for n in 0..100 {
        // Spread over the list.
        let place = n * 37 % 100;
        let (server, path) = match place {
            _ if place < silent => (&quiet, 0),
            _ if place < silent + slow => (&late, place - silent),
            _ => (&good, 0),
        };
        let port = server.port().unwrap();
        let feed = world.named(&format!("h{n}.example"), port, &path.to_string());
        world.follow_as(&feed, worked);
    }
    let start = Instant::now();
    let since = || (start.elapsed() * FASTER).as_secs_f32();
    let refresh = spawn(&world.refresher_of_all(), Which::Due);
    let mut there = [None; 2];
    let expected = [("Good", 100 - silent - slow), ("Late", slow)];
    while !refresh.is_finished() {
        let titles = world.titles();
        for (there, (title, all)) in there.iter_mut().zip(expected) {
            if titles.iter().filter(|one| *one == title).count() == all {
                there.get_or_insert_with(since);
            }
        }
        sleep(Duration::from_millis(30)).await;
    }
    assert!(refresh.await.unwrap());
    assert_eq!(world.titles().len(), 100 - silent, "slow ones come too");
    let [good, late] = there.map(|at| at.unwrap_or_else(since));
    let end = since();
    format!(
        "{silent} silent, {slow} slow, worked before: {worked}: \
         good {good:.1} s, slow {late:.1} s, end {end:.1} s"
    )
}
