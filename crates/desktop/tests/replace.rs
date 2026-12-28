//! Another feed in the place of one that stopped, and Undo, through the commands.

mod common;

use common::{Setup, html, item, rss, xml};
use feedstone_core::{catalogue, store::FetchState};
use jiff::Timestamp;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

fn stop(setup: &Setup, id: &str) {
    let state = FetchState {
        stopped_at: Some(Timestamp::now()),
        ..FetchState::default()
    };
    let id = id.parse().unwrap();
    setup.store().set_fetch_state(id, &state).unwrap();
}

/// A stopped feed whose site is the server of the test.
fn dead(setup: &Setup, at: &str) -> String {
    let site = setup.url("/").parse().unwrap();
    let link = setup.url(at).parse().unwrap();
    let id = setup.store().add_feed(&link, "Old", Some(&site)).unwrap();
    stop(setup, &id.to_string());
    id.to_string()
}

fn follow(setup: &Setup, id: &str) -> String {
    let feed = catalogue::feeds().iter().find(|feed| feed.id == id);
    let feed = feed.unwrap();
    let id = setup
        .store()
        .add_feed(&feed.url, id, Some(&feed.site))
        .unwrap();
    id.to_string()
}

fn site_with_a_feed() -> Setup {
    let setup = Setup::new();
    let link = "<link rel=alternate type=application/rss+xml href=/new>";
    setup.serve("/", html(link));
    setup.serve("/new", xml(&rss("New", &item("Light", "", "Text"))));
    setup
}

fn seen(setup: &Setup) -> Value {
    let all = ["feeds", "folders"].map(|command| setup.call(command, json!({})).unwrap());
    json!(all)
}

fn of(setup: &Setup, id: &str) -> Option<Value> {
    let feeds = setup.call("feeds", json!({})).unwrap();
    let mut feeds = feeds.as_array().unwrap().iter();
    feeds.find(|feed| feed["id"] == id).cloned()
}

fn find(setup: &Setup, id: &str) -> Result<Value, Value> {
    setup.call("find_replacement", json!({ "id": id }))
}

fn replace(setup: &Setup, id: &str, link: &str) -> Result<Value, Value> {
    setup.call("replace_feed", json!({ "id": id, "link": link }))
}

fn undo(setup: &Setup, id: &str) -> Result<Value, Value> {
    setup.call("undo_replace", json!({ "id": id }))
}

fn not_found() -> Result<Value, Value> {
    Err(json!("not_found"))
}

#[test]
fn a_new_address_is_found_taken_and_given_back() {
    let setup = site_with_a_feed();
    let old = dead(&setup, "/old");
    let settings = json!({ "id": old, "fullPage": true });
    setup.call("set_feed_full_page", settings).unwrap();
    let before = seen(&setup);
    assert_eq!(of(&setup, &old).unwrap()["stopped"]["canLook"], true);

    let found = find(&setup, &old).unwrap();
    let link = setup.url("/new");
    assert_eq!(
        found,
        json!({ "title": "New", "host": "127.0.0.1", "link": link })
    );
    assert_eq!(seen(&setup), before, "nothing from it was saved");

    let changes = setup.changes();
    let replaced = replace(&setup, &old, &link).unwrap();
    assert!(setup.changes() > changes);
    let new = replaced["feed"]["id"].as_str().unwrap();
    assert_eq!(replaced["wasThere"], false);
    assert_eq!(replaced["feed"]["fullPage"], true);
    assert_eq!(replaced["feed"], of(&setup, new).unwrap());
    assert!(of(&setup, &old).is_none());
    assert_eq!(setup.titles(), ["Light"]);
    // A click too many.
    assert_eq!(replace(&setup, &old, &link), not_found());

    assert_eq!(undo(&setup, &old), Ok(json!(null)));
    assert_eq!(seen(&setup), before);
    assert_eq!(undo(&setup, &old), Ok(json!(null)), "a second click");
    assert_eq!(seen(&setup), before);
    assert_eq!(setup.hits("/old"), 0);
}

#[test]
fn only_what_was_offered_for_this_feed_can_take_its_place() {
    let setup = site_with_a_feed();
    let (old, other) = (dead(&setup, "/old"), dead(&setup, "/other"));
    let link = setup.url("/new");
    let before = seen(&setup);
    // Before the search, and then for the other feed.
    assert_eq!(replace(&setup, &old, &link), not_found());
    find(&setup, &old).unwrap();
    assert_eq!(replace(&setup, &other, &link), not_found());
    for link in [&setup.url("/evil"), "file:///etc/passwd", "", "x"] {
        assert_eq!(replace(&setup, &old, link), not_found());
    }
    assert_eq!(seen(&setup), before);
    assert_eq!(setup.hits("/evil"), 0);
}

/// Then nobody sees the message with Undo any more.
#[test]
fn a_restart_ends_in_one_of_the_two_states() {
    let setup = site_with_a_feed();
    let old = dead(&setup, "/old");
    find(&setup, &old).unwrap();
    replace(&setup, &old, &setup.url("/new")).unwrap();
    let after = seen(&setup);
    let setup = setup.restart();
    assert_eq!(seen(&setup), after);
    assert_eq!(undo(&setup, &old), not_found());
    assert_eq!(seen(&setup), after);
}

#[test]
fn a_site_that_names_no_other_feed_gives_none() {
    let setup = Setup::new();
    setup.serve("/", html("<p>Closed"));
    let old = dead(&setup, "/old");
    assert_eq!(find(&setup, &old), Ok(json!(null)));
    // One that works has nothing to look for.
    let works = setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    assert_eq!(find(&setup, &works), not_found());
}

/// All without a request: the site could learn that the user reads there.
#[test]
fn a_feed_of_the_catalogue_is_offered_and_taken() {
    let setup = Setup::offline();
    let old = follow(&setup, "the_conversation_es");
    // The third one of the site.
    follow(&setup, "the_conversation_br");
    assert_eq!(of(&setup, &old).unwrap()["stopped"], json!(null));
    stop(&setup, &old);
    let offered = |setup: &Setup| of(setup, &old).unwrap()["stopped"]["replacement"].clone();
    let feeds = catalogue::feeds().iter();
    let other = feeds
        .clone()
        .find(|feed| feed.id == "the_conversation_global");
    let other = other.unwrap();
    let expected = json!({
        "title": other.title,
        "host": other.site.host_str().unwrap(),
        "link": other.url.as_str(),
    });
    assert_eq!(offered(&setup), expected);

    // It cannot be reached now.
    let before = seen(&setup);
    let link = other.url.as_str();
    assert!(replace(&setup, &old, link).is_err());
    assert_eq!(seen(&setup), before);

    // One that is followed is there already.
    let new = follow(&setup, "the_conversation_global");
    let before = seen(&setup);
    let replaced = replace(&setup, &old, link).unwrap();
    assert_eq!(
        (&replaced["feed"]["id"], &replaced["wasThere"]),
        (&json!(new), &json!(true))
    );
    assert!(of(&setup, &old).is_none());
    undo(&setup, &old).unwrap();
    assert_eq!(seen(&setup), before);
}

/// Such as on a full disk.
#[test]
fn an_undo_that_failed_can_be_repeated() {
    let setup = site_with_a_feed();
    let old = dead(&setup, "/old");
    find(&setup, &old).unwrap();
    let before = seen(&setup);
    replace(&setup, &old, &setup.url("/new")).unwrap();
    let after = seen(&setup);
    let sql = rusqlite::Connection::open(setup.folder.0.join("feedstone.db")).unwrap();
    let broken = "CREATE TRIGGER broken BEFORE UPDATE ON subscription
        BEGIN SELECT RAISE(ABORT, 'broken'); END;";
    sql.execute_batch(broken).unwrap();
    assert_eq!(undo(&setup, &old), Err(json!("storage")));
    assert_eq!(seen(&setup), after);
    sql.execute_batch("DROP TRIGGER broken").unwrap();
    undo(&setup, &old).unwrap();
    assert_eq!(seen(&setup), before);
}

/// The UI undoes the newest first, but nothing here relies on that.
#[test]
fn feeds_with_the_same_replacement_come_back_in_any_order() {
    for is_newest_first in [true, false] {
        let setup = site_with_a_feed();
        let mut olds = [dead(&setup, "/old"), dead(&setup, "/other")];
        let before = seen(&setup);
        let link = setup.url("/new");
        for old in &olds {
            find(&setup, old).unwrap();
            replace(&setup, old, &link).unwrap();
        }
        if is_newest_first {
            olds.reverse();
        }
        undo(&setup, &olds[0]).unwrap();
        let feeds = setup.call("feeds", json!({})).unwrap();
        assert_eq!(feeds.as_array().unwrap().len(), 2, "{is_newest_first}");
        assert!(of(&setup, &olds[1]).is_none());
        undo(&setup, &olds[1]).unwrap();
        assert_eq!(seen(&setup), before, "{is_newest_first}");
    }
}

/// The UI has a text of its own for it.
#[test]
fn a_site_that_names_a_feed_of_no_use_has_its_own_code() {
    let setup = site_with_a_feed();
    setup.serve("/new", ResponseTemplate::new(403));
    let old = dead(&setup, "/old");
    assert_eq!(find(&setup, &old), Err(json!("not_a_feed")));
}
