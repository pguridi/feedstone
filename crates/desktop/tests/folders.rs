//! Folders, their lists and the choices for a feed, through the commands.

mod common;

use common::{Setup, item, rss, xml};
use serde_json::{Value, json};

fn create(setup: &Setup, parent: Value, name: &str) -> String {
    let args = json!({ "parent": parent, "name": name });
    let id = setup.call("create_folder", args).unwrap();
    id.as_str().unwrap().to_owned()
}

fn tree(setup: &Setup) -> Value {
    setup.call("folders", json!({})).unwrap()
}

fn list(setup: &Setup, list: &Value) -> Value {
    let args = json!({ "list": list, "cursor": null });
    setup.call("articles_in", args).unwrap()
}

fn titles(page: &Value) -> Vec<&str> {
    let items = page["items"].as_array().unwrap().iter();
    items.map(|card| card["title"].as_str().unwrap()).collect()
}

/// The answer to a call, after which the UI must have heard so many times that something changed.
fn heard(setup: &Setup, times: usize, command: &str, args: Value) -> Result<Value, Value> {
    let before = setup.changes();
    let answer = setup.call(command, args);
    assert_eq!(setup.changes(), before + times, "{command}");
    answer
}

#[test]
fn every_change_of_the_folders_is_told_once_and_one_that_fails_is_not() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let place = tree(&setup)[0]["id"].clone();
    assert_eq!(
        tree(&setup),
        json!([{ "type": "feed", "id": place, "feedId": feed }])
    );

    let done = Ok(json!(null));
    let sea = heard(
        &setup,
        1,
        "create_folder",
        json!({ "parent": null, "name": "Sea" }),
    )
    .unwrap();
    let args = json!({ "id": sea, "name": "Coast" });
    assert_eq!(heard(&setup, 1, "rename_folder", args), done);
    let args = json!({ "id": place, "folder": sea, "before": null });
    assert_eq!(heard(&setup, 1, "move_node", args), done);
    let inside = json!({ "type": "feed", "id": place, "feedId": feed });
    let coast = json!({ "type": "folder", "id": sea, "name": "Coast", "children": [inside] });
    assert_eq!(tree(&setup), json!([coast]));

    let not_allowed = Err(json!("not_allowed"));
    for (command, args) in [
        (
            "move_node",
            json!({ "id": sea, "folder": sea, "before": null }),
        ),
        ("rename_folder", json!({ "id": sea, "name": "\n" })),
        ("remove_place", json!({ "id": place })),
    ] {
        assert_eq!(heard(&setup, 0, command, args), not_allowed, "{command}");
    }
    assert_eq!(tree(&setup), json!([coast]));
}

#[test]
fn a_removed_folder_comes_back_once() {
    let setup = Setup::new();
    let outer = create(&setup, json!(null), "Outer");
    create(&setup, json!(outer), "Inner");
    let before = tree(&setup);
    let id = json!({ "id": outer });
    for _ in 0..2 {
        heard(&setup, 1, "remove_folder", id.clone()).unwrap();
        assert_eq!(tree(&setup)[0]["name"], "Inner");
        heard(&setup, 1, "restore_folder", id.clone()).unwrap();
        assert_eq!(tree(&setup), before);
        let again = heard(&setup, 0, "restore_folder", id.clone());
        assert_eq!(again, Err(json!("not_found")));
    }
    // Only this app knows what it held.
    setup.call("remove_folder", id.clone()).unwrap();
    let setup = setup.restart();
    assert_eq!(setup.call("restore_folder", id), Err(json!("not_found")));
}

#[test]
fn all_that_a_list_showed_is_marked_as_done_and_comes_back() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let feed = json!({ "type": "feed", "id": feed });
    let shown = list(&setup, &feed);
    assert_eq!(titles(&shown), ["Light"]);
    let two = item("Light", "", "Text") + &item("Late", "", "Text");
    setup.serve("/feed", xml(&rss("Pier", &two)));
    setup.call("refresh", json!({})).unwrap();

    let args = |moment: &Value| json!({ "list": feed, "moment": moment });
    let wrong = heard(&setup, 0, "done_all", args(&json!("nonsense")));
    assert_eq!(wrong, Err(json!("not_found")));
    let done = heard(&setup, 1, "done_all", args(&shown["moment"])).unwrap();
    assert_eq!(done["count"], 1);
    assert_eq!(titles(&list(&setup, &feed)), ["Late"]);
    // Without a moment, all of it.
    let rest = heard(&setup, 1, "done_all", args(&json!(null))).unwrap();
    assert_eq!(rest["count"], 1);
    assert!(titles(&list(&setup, &feed)).is_empty());

    heard(&setup, 1, "undo_done_all", json!({ "at": done["at"] })).unwrap();
    assert_eq!(titles(&list(&setup, &feed)), ["Light"]);
}

#[test]
fn the_choices_for_a_feed_are_stored_and_told() {
    let setup = Setup::new();
    let id = setup.add("/feed", &rss("Pier", ""));
    let with = |name: &str, value: Value| {
        let mut args = json!({ "id": id });
        args[name] = value;
        args
    };
    for (command, args, field, expected) in [
        (
            "set_feed_private",
            with("isPrivate", json!(true)),
            "private",
            json!(true),
        ),
        (
            "set_feed_full_page",
            with("fullPage", json!(true)),
            "fullPage",
            json!(true),
        ),
        (
            "set_feed_interval",
            with("interval", json!("h3")),
            "checkedEvery",
            json!(180),
        ),
        (
            "set_feed_interval",
            with("interval", json!(null)),
            "interval",
            json!(null),
        ),
        (
            "rename_feed",
            with("name", json!("Harbour")),
            "title",
            json!("Harbour"),
        ),
        (
            "rename_feed",
            with("name", json!(null)),
            "title",
            json!("Pier"),
        ),
    ] {
        heard(&setup, 1, command, args).unwrap();
        let feeds = setup.call("feeds", json!({})).unwrap();
        assert_eq!(feeds[0][field], expected, "{command}");
    }

    // The interval of the app too, but not its other settings.
    let mut settings = setup.call("settings", json!({})).unwrap();
    settings["theme"] = json!("dark");
    heard(&setup, 0, "save_settings", json!({ "settings": settings })).unwrap();
    settings["interval"] = json!("h12");
    heard(&setup, 1, "save_settings", json!({ "settings": settings })).unwrap();
    let feeds = setup.call("feeds", json!({})).unwrap();
    assert_eq!(feeds[0]["checkedEvery"], 720);
}
