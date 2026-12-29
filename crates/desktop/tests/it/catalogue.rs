//! The catalogue, through the commands. Its feeds are real, so nothing here may reach a network.

use crate::common::{Setup, item, rss, save, wait};
use feedstone_core::{
    catalogue::{self, icons},
    store::FetchState,
};
use jiff::SignedDuration;
use serde_json::{Value, json};

fn catalogue_of(setup: &Setup) -> Value {
    setup.call("catalogue", json!({})).unwrap()
}

fn feed<'a>(catalogue: &'a Value, id: &str) -> Option<&'a Value> {
    let mut feeds = catalogue["feeds"].as_array().unwrap().iter();
    feeds.find(|feed| feed["id"] == id)
}

fn follow(setup: &Setup, ids: &[&str]) -> Value {
    setup
        .call("follow_catalogue", json!({ "ids": ids }))
        .unwrap()
}

fn suggestions(catalogue: &Value) -> &Vec<Value> {
    catalogue["suggestions"].as_array().unwrap()
}

/// Follows a feed without the app, so that nothing is asked.
fn store_feed(setup: &Setup, link: &str) -> String {
    let feed = setup.store().add_feed(&link.parse().unwrap(), "Mine", None);
    feed.unwrap().to_string()
}

/// It stopped after the last check of the catalogue.
fn stop(setup: &Setup, id: &str) {
    let state = FetchState {
        stopped_at: Some(catalogue::checked() + SignedDuration::from_secs(1)),
        ..FetchState::default()
    };
    let id = id.parse().unwrap();
    setup.store().set_fetch_state(id, &state).unwrap();
}

#[test]
fn it_has_every_topic_and_feed_without_an_address() {
    let setup = Setup::offline();
    let answer = catalogue_of(&setup);
    let count = |list: &str| answer[list].as_array().unwrap().len();
    assert_eq!(count("topics"), catalogue::topics().len());
    assert_eq!(count("feeds"), catalogue::feeds().len());
    assert_eq!(
        feed(&answer, "lwn").unwrap(),
        &json!({
            "id": "lwn",
            "title": "LWN.net",
            "host": "lwn.net",
            "description": {
                "en": "Detailed reporting on the Linux kernel and free software",
                "es": "Información detallada sobre el núcleo Linux y el software libre",
                "pt": "Reportagem detalhada sobre o kernel Linux e o software livre",
            },
            "topics": ["linux", "open_source"],
            "language": "en",
            "country": "US",
            "kind": "newspaper",
            "rhythm": "many_daily",
            "text": "whole",
            "firstRun": true,
            "followed": null,
            "icon": icons::name_for("lwn").unwrap(),
        })
    );
    assert_eq!(answer["topics"][1]["parent"], "news");
    let answer_text = answer.to_string();
    assert!(!answer_text.contains("://"));
    // The names of the icons are a small part of it.
    let icons = answer["feeds"].as_array().unwrap().iter();
    let icons: usize = icons.map(|feed| feed["icon"].to_string().len() + 8).sum();
    assert!(
        icons * 20 < answer_text.len(),
        "{icons} of {}",
        answer_text.len()
    );
    // Nothing is followed yet.
    assert!(suggestions(&answer).is_empty());
}

#[test]
fn opening_the_catalogue_asks_nobody() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let lwn = store_feed(&setup, "https://lwn.net/headlines/rss");
    let requests = || wait(setup.server.received_requests()).unwrap().len();
    let feeds = || setup.call("feeds", json!({})).unwrap();
    let (asked, changes, before) = (requests(), setup.changes(), feeds());
    for _ in 0..3 {
        assert_eq!(
            feed(&catalogue_of(&setup), "lwn").unwrap()["followed"],
            json!(lwn)
        );
    }
    // A feed that was asked would have an error by now, or another state.
    assert_eq!(
        (requests(), setup.changes(), feeds()),
        (asked, changes, before)
    );
}

#[test]
fn follow_adds_at_the_top_level_and_answers_before_any_request() {
    let setup = Setup::offline();
    let unknown = ["nonsense", "", "../x", "https://lwn.net/headlines/rss"];
    let before = setup.changes();
    assert_eq!(follow(&setup, &unknown), json!(0));
    assert_eq!(setup.changes(), before, "nothing is new");

    let ids = [&["lwn", "xataka", "lwn"][..], &unknown].concat();
    assert_eq!(follow(&setup, &ids), json!(2));
    let tree = setup.call("folders", json!({})).unwrap();
    let tree = tree.as_array().unwrap();
    assert_eq!(tree.len(), 2);
    assert!(tree.iter().all(|node| node["type"] == "feed"));
    let answer = catalogue_of(&setup);
    let known: Vec<_> = tree.iter().map(|node| &node["feedId"]).collect();
    for id in ["lwn", "xataka"] {
        assert!(
            known.contains(&&feed(&answer, id).unwrap()["followed"]),
            "{id}"
        );
    }
    assert_eq!(follow(&setup, &["lwn"; 10_000]), json!(0));
}

#[test]
fn another_spelling_is_not_followed_twice() {
    let setup = Setup::offline();
    store_feed(&setup, "http://www.lwn.net/headlines/rss/");
    // Another address of the same feed, which its site leads there.
    store_feed(&setup, "https://www.xataka.com/index.xml");
    assert_eq!(follow(&setup, &["lwn", "xataka"]), json!(0));
    assert_eq!(count(&setup), 2);
}

fn first_run() -> Vec<&'static str> {
    let feeds = catalogue::feeds().iter().filter(|feed| feed.first_run);
    feeds.map(|feed| feed.id.as_str()).collect()
}

fn count(setup: &Setup) -> usize {
    let feeds = setup.call("feeds", json!({})).unwrap();
    feeds.as_array().unwrap().len()
}

#[test]
fn all_feeds_of_the_first_run_can_be_followed_at_once() {
    let setup = Setup::offline();
    let ids = first_run();
    assert_eq!(follow(&setup, &ids), json!(ids.len()));
    assert_eq!(count(&setup), ids.len());
    assert_eq!(follow(&setup, &ids), json!(0));
}

/// Versions before the catalogue had a short list of their own. Not all of its feeds are in the
/// catalogue, and the user may have renamed or removed some.
#[test]
fn whoever_began_with_the_old_lists_loses_and_doubles_nothing() {
    let setup = Setup::offline();
    let old = [
        "https://blog.rust-lang.org/feed.xml",
        "https://www.xataka.com/feedburner.xml",
        "https://feed.itsfoss.com/",
        // Not on the first run.
        "https://www.microsiervos.com/index.xml",
        // Not in the catalogue.
        "https://web.dev/static/blog/feed.xml",
        "https://jornal.unicamp.br/feed/",
    ];
    let ids = old.map(|link| store_feed(&setup, link));
    let removed = store_feed(&setup, "https://martinfowler.com/feed.atom");
    setup.call("remove_feed", json!({ "id": removed })).unwrap();

    let wanted = first_run();
    assert_eq!(follow(&setup, &wanted), json!(wanted.len() - 3));
    assert_eq!(count(&setup), wanted.len() + 3);
    let feeds = setup.call("feeds", json!({})).unwrap();
    for id in &ids {
        let mut same = feeds.as_array().unwrap().iter();
        let kept = same.find(|feed| feed["id"] == json!(id)).unwrap();
        assert_eq!(kept["title"], "Mine");
    }
}

#[test]
fn a_feed_that_stopped_and_was_removed_is_left_out() {
    let setup = Setup::offline();
    let id = store_feed(&setup, "https://lwn.net/headlines/rss");
    stop(&setup, &id);
    assert_eq!(
        feed(&catalogue_of(&setup), "lwn").unwrap()["followed"],
        json!(id)
    );
    setup.call("remove_feed", json!({ "id": id })).unwrap();
    let answer = catalogue_of(&setup);
    assert_eq!(feed(&answer, "lwn"), None);
    let others = answer["feeds"].as_array().unwrap().len();
    assert_eq!(others, catalogue::feeds().len() - 1);
}

#[test]
fn suggestions_name_the_followed_feeds_and_keep_to_the_languages() {
    let setup = Setup::offline();
    let lwn = store_feed(&setup, "https://lwn.net/headlines/rss");
    for (changes, language) in [
        (json!({ "reading": ["pt"] }), "pt"),
        // Until the user chooses, it is the language of the app.
        (json!({ "reading": [], "language": "es" }), "es"),
        (json!({ "reading": ["en"], "language": "es" }), "en"),
    ] {
        save(&setup.window, changes);
        let answer = catalogue_of(&setup);
        // With one feed followed, some languages have only two that fit, with its own main topic.
        assert!(suggestions(&answer).len() >= 2, "{language}");
        for one in suggestions(&answer) {
            let suggested = feed(&answer, one["id"].as_str().unwrap()).unwrap();
            assert_eq!(suggested["language"], language, "{one}");
            assert_eq!(suggested["followed"], json!(null), "{one}");
            assert_eq!(one["because"], json!([lwn]));
        }
    }
}

/// Its site tells what the user likes, and that is all that leaves Rust.
#[test]
fn a_private_feed_with_a_token_never_reaches_the_answer() {
    let setup = Setup::offline();
    save(&setup.window, json!({ "reading": ["en"] }));
    let link = "https://me:PASSWORD@lwn.net/headlines/mine?token=SECRET#HASH";
    let mine = store_feed(&setup, link);
    let answer = catalogue_of(&setup);
    assert_eq!(feed(&answer, "lwn").unwrap()["followed"], json!(null));
    assert_eq!(suggestions(&answer)[0]["because"], json!([mine]));
    let text = answer.to_string();
    for secret in ["PASSWORD", "SECRET", "HASH", "://", "token="] {
        assert!(!text.contains(secret), "{secret}");
    }
}

/// Suggesting it again would send the user back to what they removed.
#[test]
fn a_hidden_feed_is_not_suggested() {
    let setup = Setup::offline();
    save(&setup.window, json!({ "reading": ["en"] }));
    store_feed(&setup, "https://lwn.net/headlines/rss");
    let first = suggestions(&catalogue_of(&setup))[0]["id"].clone();
    let of = |feed: &&catalogue::CatalogueFeed| first == *feed.id;
    let link = &catalogue::feeds().iter().find(of).unwrap().url;
    let id = store_feed(&setup, link.as_str());
    stop(&setup, &id);
    setup.call("remove_feed", json!({ "id": id })).unwrap();
    let answer = catalogue_of(&setup);
    assert!(suggestions(&answer).iter().all(|one| one["id"] != first));
    assert!(!suggestions(&answer).is_empty());
}

#[test]
fn a_feed_can_be_followed_beside_another_of_its_site() {
    let setup = Setup::offline();
    let other = store_feed(&setup, "https://lwn.net/security/feed");
    assert_eq!(follow(&setup, &["lwn"]), json!(1));
    let answer = catalogue_of(&setup);
    let followed = &feed(&answer, "lwn").unwrap()["followed"];
    assert!(followed.is_string());
    assert_ne!(followed, &json!(other));
}

/// The address of a feed is often that of a service, which says nothing to the user.
#[test]
fn the_host_is_that_of_the_site() {
    let answer = catalogue_of(&Setup::offline());
    let ars = feed(&answer, "ars_technica").unwrap();
    assert_eq!(ars["host"], "arstechnica.com");
}

#[test]
fn a_look_asks_only_a_feed_of_the_catalogue_and_stores_nothing() {
    let setup = Setup::offline();
    for id in ["", "LWN", "https://lwn.net/", "' OR 1"] {
        let answer = setup.call("look_at_catalogue", json!({ "id": id }));
        assert_eq!(answer, Err(json!("not_found")), "{id}");
    }
    let answer = setup.call("look_at_catalogue", json!({ "id": "lwn" }));
    assert_eq!(answer, Err(json!("timeout")));
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([])));
    assert_eq!(setup.changes(), 0);
}

/// The one that was loaded for it comes from `feeds`, and this one stands in for it when there is none.
#[test]
fn a_followed_feed_has_the_icon_that_ships_until_its_address_gets_another_owner() {
    let setup = Setup::new();
    let icon = |id: &str| feed(&catalogue_of(&setup), id).unwrap()["icon"].clone();
    let shipped = |id: &str| json!(icons::name_for(id).unwrap());
    store_feed(&setup, "https://lwn.net/headlines/rss");
    let xataka = &catalogue::feeds().iter().find(|feed| feed.id == "xataka");
    store_feed(&setup, xataka.unwrap().url.as_str());
    assert_eq!(
        (icon("lwn"), icon("xataka")),
        (shipped("lwn"), shipped("xataka"))
    );
    // It stopped, and the user adds it again.
    let lwn = store_feed(&setup, "https://lwn.net/headlines/rss");
    stop(&setup, &lwn);
    assert_eq!(store_feed(&setup, "https://lwn.net/headlines/rss"), lwn);
    assert_eq!(
        (icon("lwn"), icon("xataka")),
        (Value::Null, shipped("xataka"))
    );
    let catalogue = catalogue_of(&setup);
    assert_eq!(feed(&catalogue, "lwn").unwrap()["followed"], json!(lwn));
}
