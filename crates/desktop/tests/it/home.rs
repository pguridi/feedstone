//! Home, reading states and settings, through the commands.

use crate::common::{Setup, item, rss, until, xml};
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

fn ids(cards: &Value) -> Vec<&str> {
    let cards = cards.as_array().unwrap().iter();
    cards.map(|card| card["id"].as_str().unwrap()).collect()
}

/// An app with one feed of this many articles, and the ID of the feed.
fn with_articles(count: usize) -> (Setup, String) {
    let setup = Setup::new();
    let items: String = (0..count)
        .map(|n| item(&format!("Article {n}"), "", "Text"))
        .collect();
    let feed = setup.add("/feed", &rss("Pier", &items));
    (setup, feed)
}

#[test]
fn an_important_feed_fills_priority() {
    let (setup, feed) = with_articles(25);
    let before = setup.changes();
    let args = json!({ "id": feed, "important": true });
    assert_eq!(setup.call("set_feed_important", args), Ok(json!(null)));
    assert_eq!(setup.changes(), before + 1);

    let first = setup.home();
    assert_eq!(ids(&first["priority"]).len(), 10);
    assert_eq!(ids(&first["rest"]).len(), 15);
    assert_eq!(
        first["priority"][0]["reason"],
        json!({ "code": "important_feed" })
    );
    assert_eq!(first["priority"][0]["site"], "Pier");
    assert_eq!(first["canShowMore"], true);
    let more = setup.call("more_priority", json!({})).unwrap();
    assert_eq!(ids(&more["priority"]).len(), 20);
    let feeds = setup.call("feeds", json!({})).unwrap();
    assert_eq!(
        (&feeds[0]["important"], &feeds[0]["checkedEvery"]),
        (&json!(true), &json!(30))
    );
    let unread = setup.call("unread", json!({})).unwrap();
    let id = feeds[0]["id"].as_str().unwrap();
    assert_eq!(
        unread,
        json!({ "feeds": { id: 25 }, "folders": {}, "unchecked": 0 })
    );
}

#[test]
fn a_post_without_a_title_has_its_first_words_in_the_lists_and_in_the_reader() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("", "", "The boats are back.")));
    let card = &setup.home()["rest"][0];
    assert_eq!(card["title"], "The boats are back.");
    let args = json!({ "id": card["id"], "asked": true });
    let article = setup.call("open_article", args).unwrap();
    // Its text says them already, so they are no title.
    assert_eq!(article["title"], "");
    assert_eq!(article["opening"], "The boats are back.");
}

#[test]
fn long_lists_come_in_pages() {
    let (setup, _) = with_articles(130);
    let first = setup.home();
    let next = setup
        .call(
            "home",
            json!({ "cursor": first["next"], "isBehind": false }),
        )
        .unwrap();
    assert_eq!(
        (ids(&first["rest"]).len(), ids(&next["rest"]).len()),
        (100, 30)
    );
    assert_eq!(next["next"], json!(null));
    for cursor in ["", "nonsense", "2026-12-27T00:00:00Z_x"] {
        for list in ["home", "saved"] {
            let result = setup.call(list, json!({ "cursor": cursor, "isBehind": false }));
            assert_eq!(result, Err(json!("not_found")), "{list} {cursor}");
        }
    }
}

#[test]
fn done_and_saved_can_be_set_and_undone() {
    let (setup, _) = with_articles(1);
    let article = setup.article("Article 0");
    let set = |command: &str, name: &str, value: bool| {
        setup
            .call(command, json!({ "id": article, name: value }))
            .unwrap()
    };
    let saved = || setup.call("saved", json!({ "cursor": null })).unwrap()["items"].clone();
    set("set_saved", "saved", true);
    assert_eq!(ids(&saved()), [article.as_str()]);
    set("set_done", "done", true);
    assert!(ids(&setup.home()["rest"]).is_empty());
    let view = setup
        .call("open_article", json!({ "id": article, "asked": true }))
        .unwrap();
    assert_eq!(
        (&view["saved"], &view["done"]),
        (&json!(true), &json!(true))
    );
    set("set_done", "done", false);
    set("set_saved", "saved", false);
    assert_eq!(ids(&setup.home()["rest"]), [article.as_str()]);
    assert!(ids(&saved()).is_empty());
}

#[test]
fn a_removed_feed_comes_back_as_it_was() {
    let (setup, feed) = with_articles(3);
    let id = json!({ "id": feed });
    let important = json!({ "id": feed, "important": true });
    setup.call("set_feed_important", important).unwrap();
    let (before, feeds) = (setup.home(), setup.call("feeds", json!({})).unwrap());

    let changes = setup.changes();
    assert_eq!(setup.call("remove_feed", id.clone()), Ok(json!(null)));
    assert_eq!(setup.changes(), changes + 1);
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([])));
    assert!(ids(&setup.home()["priority"]).is_empty());

    // The second time it is there already, which is as good.
    for _ in 0..2 {
        assert_eq!(setup.call("restore_feed", id.clone()), Ok(json!(null)));
        assert_eq!(setup.home(), before);
        assert_eq!(setup.call("feeds", json!({})), Ok(feeds.clone()));
    }
    assert!(setup.changes() > changes + 1);
}

#[test]
fn a_removed_feed_is_not_fetched() {
    let (setup, feed) = with_articles(1);
    setup.call("remove_feed", json!({ "id": feed })).unwrap();
    let before = setup.hits("/feed");
    setup.call("refresh", json!({})).unwrap();
    assert_eq!(setup.hits("/feed"), before);
}

#[test]
fn a_feed_says_why_it_failed_until_it_works_again() {
    let (setup, _) = with_articles(1);
    let error = || {
        setup.call("refresh", json!({})).unwrap();
        setup.call("feeds", json!({})).unwrap()[0]["lastError"].clone()
    };
    let good = rss("Pier", &item("Article 0", "", "Text"));
    for (answer, code) in [
        (ResponseTemplate::new(404), json!("not_found")),
        (ResponseTemplate::new(403), json!("refused")),
        (xml("<p>secret"), json!("not_a_feed")),
        (xml(&good), json!(null)),
    ] {
        setup.serve("/feed", answer);
        assert_eq!(error(), code);
    }
}

#[test]
fn settings_are_kept_and_a_damaged_value_stops_nothing() {
    let setup = Setup::new();
    let mut settings = setup.call("settings", json!({})).unwrap();
    settings["language"] = json!("pt");
    settings["reader"]["size"] = json!(22.0);
    let args = json!({ "settings": settings });
    assert_eq!(setup.call("save_settings", args), Ok(settings.clone()));

    let again = setup.restart();
    assert_eq!(again.call("settings", json!({})), Ok(settings.clone()));

    let file = rusqlite::Connection::open(again.folder.0.join("feedstone.db")).unwrap();
    file.execute(
        r#"UPDATE setting SET value = '{"language":7,"theme":"dark"'"#,
        [],
    )
    .unwrap();
    let read = again.call("settings", json!({})).unwrap();
    assert_eq!(read["language"], "auto");
    feedstone_desktop::start(again.app.handle());
    until("the app works", || again.call("feeds", json!({})).is_ok());
}

#[test]
fn the_first_refresh_of_a_day_closes_its_set_also_when_feeds_fail() {
    let feed_of = |count: usize| {
        let items = (0..count).map(|n| item(&format!("Article {n}"), "", "Text"));
        xml(&rss("Pier", &items.collect::<String>()))
    };
    for first in [feed_of(2), ResponseTemplate::new(503)] {
        let (setup, feed) = with_articles(2);
        let important = json!({ "id": feed, "important": true });
        setup.call("set_feed_important", important).unwrap();
        assert_eq!(ids(&setup.home()["priority"]).len(), 2);
        setup.serve("/feed", first);
        setup.call("refresh", json!({})).unwrap();
        setup.serve("/feed", feed_of(5));
        setup.call("refresh", json!({})).unwrap();
        let home = setup.home();
        let lists = (ids(&home["priority"]).len(), ids(&home["rest"]).len());
        assert_eq!(lists, (2, 3));
    }
}
