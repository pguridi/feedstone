//! Searching, and the work that old articles need before it finds them.

mod common;

use std::{
    thread,
    time::{Duration, Instant},
};

use common::{Setup, item, rss, titles, until, xml};
use serde_json::{Value, json};

fn search(setup: &Setup, text: &str) -> Value {
    let args = json!({ "query": text, "cursor": null });
    setup.call("search", args).unwrap()
}

fn until_all_is_indexed(setup: &Setup) {
    until("all is indexed", || search(setup, "")["indexing"] == false);
}

/// Leaves the articles as an older version of the app did, without an index and without stories.
fn make_old(setup: &Setup) {
    let file = setup.folder.0.join("feedstone.db");
    let conn = rusqlite::Connection::open(file).unwrap();
    conn.busy_timeout(Duration::from_secs(10)).unwrap();
    conn.execute_batch("UPDATE article SET page_key = NULL")
        .unwrap();
}

fn many(count: usize) -> String {
    (0..count)
        .map(|n| item(&format!("Lamp {n}"), "", "Text"))
        .collect()
}

#[test]
fn articles_are_found_by_their_words_also_when_done() {
    let setup = Setup::new();
    let items = item("Light", "", "A spiral stair") + &item("Tide", "", "Low water");
    setup.add("/feed", &rss("Pier", &items));
    let article = setup.article("Light");
    setup
        .call("set_done", json!({ "id": article, "done": true }))
        .unwrap();
    until_all_is_indexed(&setup);
    let found = search(&setup, "SPIRAL stair");
    assert_eq!(titles(&found), ["Light"]);
    assert_eq!(
        (&found["next"], &found["items"][0]["done"]),
        (&json!(null), &json!(true))
    );
    assert_eq!(search(&setup, "pier")["items"][0]["done"], false);
    assert!(titles(&search(&setup, " \" ")).is_empty());
    let wrong = json!({ "query": "pier", "cursor": "nonsense" });
    assert_eq!(setup.call("search", wrong), Err(json!("not_found")));
}

#[test]
fn a_very_long_text_is_cut() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let start = Instant::now();
    let text = "light ".repeat(200_000);
    assert_eq!(titles(&search(&setup, &text)), ["Light"]);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_renamed_feed_is_found_by_its_new_name() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    setup
        .call("rename_feed", json!({ "id": feed, "name": "Harbour" }))
        .unwrap();
    assert_eq!(titles(&search(&setup, "harbour")), ["Light"]);
    until_all_is_indexed(&setup);
    assert_eq!(titles(&search(&setup, "harbour")), ["Light"]);
    assert!(titles(&search(&setup, "pier")).is_empty());
}

/// Enough steps that a busy computer does not miss them. The UI hears once of its end.
#[test]
fn old_articles_are_prepared_after_the_start_and_the_ui_hears_once() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &many(2_000)));
    until_all_is_indexed(&setup);
    make_old(&setup);
    let setup = setup.restart();
    assert_eq!(search(&setup, "lamp")["indexing"], true);
    until_all_is_indexed(&setup);
    until("the UI hears of it", || setup.changes() > 0);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(setup.changes(), 1);
    assert_eq!(titles(&search(&setup, "lamp")).len(), 100);
}

/// Work that takes one step can still change what the lists show.
#[test]
fn the_ui_hears_of_the_first_look_also_when_little_was_left() {
    let setup = Setup::new();
    let same = item("Light", "https://news.example/light", "Text");
    setup.add("/one", &rss("One", &same));
    setup.add("/two", &rss("Two", &same));
    assert_eq!(setup.titles(), ["Light"]);
    until_all_is_indexed(&setup);
    let file = setup.folder.0.join("feedstone.db");
    let conn = rusqlite::Connection::open(file).unwrap();
    conn.busy_timeout(Duration::from_secs(10)).unwrap();
    let apart = "UPDATE article SET page_key = NULL, lead_id = NULL, shown_id = NULL";
    conn.execute_batch(apart).unwrap();
    let setup = setup.restart();
    until("they are one again", || setup.titles() == ["Light"]);
    until("the UI hears of it", || setup.changes() == 1);
}

/// Each leaves work, so each must begin it again: not only the start does.
#[test]
fn the_work_goes_on_after_a_refresh_a_new_feed_and_a_new_name() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &rss("Pier", &many(120)));
    // A refresh repairs what the feed still has by itself.
    setup.serve("/feed", xml(&rss("Pier", "")));
    setup.serve("/other", xml(&rss("Other", "")));
    let link = setup.url("/other");
    let id = json!({ "id": feed, "name": "Harbour" });
    for (command, args) in [
        ("refresh", json!({})),
        ("add_feed", json!({ "link": link })),
        ("rename_feed", id),
    ] {
        until_all_is_indexed(&setup);
        thread::sleep(Duration::from_millis(100));
        make_old(&setup);
        let before = setup.changes();
        setup.call(command, args).unwrap();
        // The command itself, and the end of the work.
        until(command, || setup.changes() == before + 2);
        assert_eq!(search(&setup, "")["indexing"], false, "{command}");
    }
}
