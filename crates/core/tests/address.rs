//! The merge of two long feeds. In a file of its own, as cargo runs one file at a time: it keeps the
//! processor busy, which would disturb tests that wait for answers.

#[allow(dead_code, reason = "only a small part is needed here")]
mod common;

use std::time::Duration;

use common::{TestStore, url};
use cpu_time::ThreadTime;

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
