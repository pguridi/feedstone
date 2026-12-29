//! The merge of two addresses of one feed.

use std::time::Duration;

use crate::common::{TestStore, url};
use cpu_time::ThreadTime;
use feedstone_core::store::FeedTopic;
use jiff::Timestamp;
use jiff::civil::date;
use uuid::Uuid;

impl TestStore {
    /// The one that goes, and the one that stays.
    fn addresses(&self) -> [Uuid; 2] {
        ["http", "https"].map(|scheme| {
            let link = url(&format!("{scheme}://a.example/feed"));
            self.store.add_feed(&link, "A", None).unwrap()
        })
    }

    fn merge(&self, [old, new]: [Uuid; 2]) {
        let answered = url("https://a.example/feed");
        assert_eq!(self.store.settle_address(old, &answered).unwrap(), new);
    }
}

/// The store is locked meanwhile, so the time must not grow with the square of the entries.
#[test]
fn a_merge_of_long_feeds_does_not_take_long() {
    for (case, key, link, title) in [
        ("nothing in common", "n", "n", "n"),
        ("one ID", "'k'", "n", "n"),
        ("one link", "n", "'k'", "n"),
        ("one title", "n", "n", "'k'"),
        ("one link and title", "n", "'k'", "'k'"),
        ("one link, no title", "n", "'k'", "NULL"),
        ("one of all", "'k'", "'k'", "'k'"),
    ] {
        let t = TestStore::new();
        let [old, new] = ["http", "https"].map(|scheme| {
            let link = url(&format!("{scheme}://a.example/feed"));
            t.store.add_feed(&link, "A", None).unwrap()
        });
        for (feed, letter) in [(old, "a"), (new, "b")] {
            let id = format!("CAST(printf('{letter}%015d', n) AS BLOB)");
            let numbers = "WITH RECURSIVE n(n) AS (
                SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 5000
            )";
            let now = "'2026-12-01T00:00:00.000000000Z'";
            t.sql()
                .execute(
                    &format!(
                        "INSERT INTO article (id, first_seen, sort_date)
                         {numbers} SELECT {id}, {now}, {now} FROM n"
                    ),
                    [],
                )
                .unwrap();
            t.sql()
                .execute(
                    &format!(
                        "INSERT INTO item (
                             feed_id, item_key, article_id, normalized_link, title_key, fingerprint
                         )
                         {numbers} SELECT ?1, {key}, {id}, {link}, {title}, 1 FROM n"
                    ),
                    [feed.as_bytes()],
                )
                .unwrap();
        }
        let answered = url("https://a.example/feed");
        let start = ThreadTime::now();
        assert_eq!(t.store.settle_address(old, &answered).unwrap(), new);
        let took = start.elapsed();
        println!("{case}: {took:?}");
        // The processor works for a small part of this. With the square of the entries it was far more.
        assert!(took < Duration::from_secs(5), "{case}: {took:?}");
    }
}

#[test]
fn a_topic_by_hand_survives_a_merge_of_addresses() {
    let of = |topics: [Option<&'static str>; 2], owner: Option<usize>| {
        let t = TestStore::new();
        let feeds = t.addresses();
        if let Some(owner) = owner {
            t.get_new_owner(feeds[owner]);
        }
        for (feed, topic) in feeds.into_iter().zip(topics) {
            if let Some(topic) = topic {
                t.choose_topic(feed, topic);
            }
        }
        t.merge(feeds);
        t.info(feeds[1]).topics
    };
    for owner in [None, Some(0), Some(1)] {
        assert_eq!(of([Some("rust"), None], owner), ["rust"], "{owner:?}");
        assert_eq!(of([None, Some("space")], owner), ["space"], "{owner:?}");
        // One that has its own keeps it.
        assert_eq!(
            of([Some("rust"), Some("space")], owner),
            ["space"],
            "{owner:?}"
        );
    }
    assert!(of([None, None], None).is_empty());
}

/// The owner may be noted for either address, and counts for both afterwards.
#[test]
fn a_merge_does_not_bring_back_a_topic_that_ended_with_the_owner() {
    for ended in [0, 1] {
        let t = TestStore::new();
        let feeds = t.addresses();
        t.choose_topic(feeds[ended], "space");
        t.get_new_owner(feeds[ended]);
        t.merge(feeds);
        let info = t.info(feeds[1]);
        assert!(info.topics.is_empty(), "{ended}");
        assert_eq!(info.topic_choice, FeedTopic::Automatic);
    }
    // One that still counts goes before one that ended, whoever has it.
    for ended in [0, 1] {
        let t = TestStore::new();
        let feeds = t.addresses();
        t.choose_topic(feeds[ended], "space");
        t.get_new_owner(feeds[ended]);
        t.choose_topic(feeds[1 - ended], "rust");
        t.merge(feeds);
        assert_eq!(t.info(feeds[1]).topics, ["rust"], "{ended}");
    }
}

/// The new owner of the other address is from after it, but the user chose it for this one.
#[test]
fn a_topic_that_counts_before_a_merge_counts_after_it() {
    let t = TestStore::new();
    let feeds = t.addresses();
    t.choose_topic(feeds[1], "space");
    t.get_new_owner(feeds[0]);
    t.merge(feeds);
    assert_eq!(t.info(feeds[1]).topics, ["space"]);
}

#[test]
fn turns_go_on_after_a_merge_of_addresses() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feeds = t.addresses();
    t.choose_topic(feeds[0], "space");
    t.pick_once(feeds[0], date(2026, 12, 27));
    t.merge(feeds);
    let never = t.follow_known("nasa");
    assert_eq!(t.last_place(date(2026, 12, 28), [never, feeds[1]]), never);
}

#[test]
fn a_damaged_pick_stops_no_merge_of_addresses() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feeds = t.addresses();
    t.choose_topic(feeds[0], "space");
    let day = date(2026, 12, 27);
    t.posts(feeds[0], 1, 0..3);
    t.store.home(Timestamp::now(), day, None).unwrap();
    t.damage_a_pick();
    t.merge(feeds);
    let picks = t.picks_of(day);
    assert_eq!(picks.len(), 3);
    assert!(picks.values().all(|(feed, _)| *feed == Some(feeds[1])));
}
