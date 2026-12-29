//! The ways of a user through Discover and the feeds that stop, from end to end, through the commands.
//! The feeds of the catalogue are real, so whoever follows one here has no network.

mod common;

use std::{
    collections::HashSet,
    env, fs,
    ops::RangeInclusive,
    path::Path,
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

use common::{Folder, Killed, Setup, html, item, rss, titles, until, xml};
use feedstone_core::{
    catalogue,
    pipeline::Sign,
    store::{FeedError, FetchState},
};
use feedstone_desktop::{hide, show};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

fn call(setup: &Setup, command: &str, args: Value) -> Value {
    let answer = setup.call(command, args);
    answer.unwrap_or_else(|code| panic!("{command}: {code}"))
}

/// The feeds of the catalogue, as Discover gets them.
fn discover(setup: &Setup) -> Vec<Value> {
    let catalogue = call(setup, "catalogue", json!({}));
    catalogue["feeds"].as_array().unwrap().clone()
}

fn suggested(setup: &Setup) -> Vec<Value> {
    let catalogue = call(setup, "catalogue", json!({}));
    let all = catalogue["suggestions"].as_array().unwrap().iter();
    all.map(|one| one["id"].clone()).collect()
}

/// The ID under which a feed of the catalogue is followed. `None` when Discover does not show it.
fn followed(setup: &Setup, id: &str) -> Option<Value> {
    let feed = discover(setup).into_iter().find(|feed| feed["id"] == id);
    feed.map(|feed| feed["followed"].clone())
}

fn feeds(setup: &Setup) -> Vec<Value> {
    let feeds = call(setup, "feeds", json!({}));
    feeds.as_array().unwrap().clone()
}

fn feed(setup: &Setup, id: &str) -> Option<Value> {
    feeds(setup).into_iter().find(|feed| feed["id"] == id)
}

fn seen(setup: &Setup) -> Value {
    json!([feeds(setup), call(setup, "folders", json!({}))])
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// Fails on each of these days, counted back from today, beside a feed that works.
fn fail(setup: &Setup, id: &str, days: RangeInclusive<i64>) {
    let (store, feed) = (setup.store(), id.parse().unwrap());
    let state = FetchState {
        failures: 1,
        last_error: Some(FeedError::NotFound),
        ..store.fetch_state(feed).unwrap()
    };
    store.set_fetch_state(feed, &state).unwrap();
    for day in days.rev() {
        let time = Timestamp::now() - SignedDuration::from_hours(24 * day);
        store.count_failure(feed, Sign::Failed, time).unwrap();
    }
}

fn export(setup: &Setup, file: &Path) -> String {
    setup.dialogs.choose(file);
    call(setup, "export_feeds", json!({ "includePrivate": false }));
    fs::read_to_string(file).unwrap()
}

fn import(setup: &Setup, file: &Path) -> Value {
    setup.dialogs.choose(file);
    call(setup, "import_feeds", json!({}))
}

/// The names in the tree, with those in a folder below it.
fn names(setup: &Setup) -> Value {
    fn of(nodes: &Value, feeds: &[Value]) -> Value {
        let nodes = nodes.as_array().unwrap().iter();
        nodes
            .map(|node| match node["type"].as_str().unwrap() {
                "feed" => {
                    let feed = feeds.iter().find(|feed| feed["id"] == node["feedId"]);
                    feed.unwrap()["title"].clone()
                }
                _ => json!([node["name"], of(&node["children"], feeds)]),
            })
            .collect()
    }
    of(&call(setup, "folders", json!({})), &feeds(setup))
}

/// Somebody opens the app for the first time, in a train without a network, and goes on for a month.
#[test]
fn from_the_first_start_to_a_replaced_feed() {
    let setup = Setup::offline();
    assert_eq!(seen(&setup), json!([[], []]));
    assert!(suggested(&setup).is_empty());

    // The first run: three topics in two languages.
    let topics = ["news", "science", "technology"];
    let first: Vec<_> = catalogue::feeds()
        .iter()
        .filter(|feed| {
            feed.first_run && ["en", "es"].contains(&&*json!(feed.language).as_str().unwrap())
        })
        .filter(|feed| {
            let topic = catalogue::topics()
                .iter()
                .find(|topic| topic.id == feed.topics[0]);
            let topic = topic.unwrap();
            topics.contains(&&**topic.parent.as_ref().unwrap_or(&topic.id))
        })
        .map(|feed| &*feed.id)
        .collect();
    assert!((12..=21).contains(&first.len()), "{first:?}");
    let added = call(&setup, "follow_catalogue", json!({ "ids": first }));
    assert_eq!(added, json!(first.len()));
    let shown = discover(&setup);
    let now: HashSet<_> = shown
        .iter()
        .filter(|feed| !feed["followed"].is_null())
        .collect();
    assert_eq!(now.len(), first.len());
    let suggestions = suggested(&setup);
    assert_eq!(suggestions.len(), 6);
    assert!(
        suggestions
            .iter()
            .all(|id| !first.contains(&id.as_str().unwrap()))
    );

    // One more in Discover, taken back, and followed again.
    let two = ["the_conversation_es", "the_conversation_global"];
    call(&setup, "follow_catalogue", json!({ "ids": two }));
    // One that is not followed yet would be offered in place of the second, and cannot be asked now.
    call(
        &setup,
        "follow_catalogue",
        json!({ "ids": ["the_conversation_br"] }),
    );
    let old = text(&followed(&setup, two[0]).unwrap());
    let new = text(&followed(&setup, two[1]).unwrap());
    call(&setup, "remove_feed", json!({ "id": old }));
    assert_eq!(followed(&setup, two[0]), Some(json!(null)));
    call(&setup, "restore_feed", json!({ "id": old }));
    assert_eq!(followed(&setup, two[0]), Some(json!(old)));
    // A look says that there is no network, and changes nothing.
    let before = seen(&setup);
    let look = setup.call("look_at_catalogue", json!({ "id": "lwn" }));
    assert!(look.is_err());
    assert_eq!(seen(&setup), before);

    // In a folder, with a name of its own.
    let folder = call(
        &setup,
        "create_folder",
        json!({ "parent": null, "name": "Essays" }),
    );
    let node = feeds_node(&setup, &old);
    call(
        &setup,
        "move_node",
        json!({ "id": node, "folder": folder, "before": null }),
    );
    call(
        &setup,
        "rename_feed",
        json!({ "id": old, "name": "Conversación" }),
    );

    // It dies. Nothing but its state changes, also over a restart.
    fail(&setup, &old, 1..=30);
    assert_eq!(feed(&setup, &old).unwrap()["stopped"], json!(null));
    fail(&setup, &old, 0..=0);
    let setup = setup.restart_offline();
    let stopped = feed(&setup, &old).unwrap();
    assert_eq!(stopped["lastError"], "not_found");
    let link = text(&stopped["stopped"]["replacement"]["link"]);
    assert_eq!(followed(&setup, two[0]), Some(json!(old)));
    let others = feeds(&setup)
        .into_iter()
        .filter(|feed| !feed["stopped"].is_null());
    assert_eq!(others.count(), 1);

    // Another feed of the site is followed already, and takes its place.
    let before = seen(&setup);
    let replaced = call(&setup, "replace_feed", json!({ "id": old, "link": link }));
    assert_eq!(
        (&replaced["feed"]["id"], &replaced["wasThere"]),
        (&json!(new), &json!(true))
    );
    assert_eq!(feed(&setup, &old), None);
    // Discover does not offer what has just died here.
    assert_eq!(followed(&setup, two[0]), None);
    assert!(!suggested(&setup).contains(&json!(two[0])));
    call(&setup, "undo_replace", json!({ "id": old }));
    assert_eq!(seen(&setup), before);
    assert_eq!(followed(&setup, two[0]), Some(json!(old)));

    // The list goes to another computer, where the feed starts fresh.
    let file = setup.folder.0.join("feeds.opml");
    let written = export(&setup, &file);
    assert_eq!(written.matches("xmlUrl").count(), feeds(&setup).len());
    let other = Setup::offline();
    let report = import(&other, &file);
    assert_eq!(report["added"], json!(feeds(&setup).len()));
    assert_eq!(names(&other), names(&setup));
    assert!(feeds(&other).iter().all(|feed| feed["stopped"].is_null()));
    let known = followed(&other, two[0]).unwrap();
    assert!(known.is_string());
    // And back here, where it is followed.
    let report = import(&setup, &file);
    assert_eq!(report["added"], 0);
    assert_eq!(
        feed(&setup, &old).unwrap()["stopped"],
        json!(null),
        "it starts fresh"
    );
}

fn feeds_node(setup: &Setup, feed: &str) -> Value {
    let tree = call(setup, "folders", json!({}));
    let mut nodes = tree.as_array().unwrap().iter();
    nodes.find(|node| node["feedId"] == feed).unwrap()["id"].clone()
}

/// A feed on the server of the test that worked, has a saved article, and stopped.
fn with_a_dead_blog(setup: &Setup) -> String {
    let site = setup.url("/");
    let blog = |items: &str| {
        let feed = rss("Blog", items);
        feed.replacen("<title>", &format!("<link>{site}</link><title>"), 1)
    };
    let id = setup.add("/blog", &blog(&item("Harbour", "", "What the blog said")));
    let saved = json!({ "id": setup.article("Harbour"), "saved": true });
    call(&setup, "set_saved", saved);
    let state = FetchState {
        last_error: Some(FeedError::Gone),
        failures: 12,
        stopped_at: Some(Timestamp::now()),
        next_at: Some(Timestamp::now() + SignedDuration::from_hours(24 * 30)),
        ..FetchState::default()
    };
    setup
        .store()
        .set_fetch_state(id.parse().unwrap(), &state)
        .unwrap();
    setup.serve(
        "/",
        html("<link rel=alternate type=application/rss+xml href=/new>"),
    );
    setup.serve("/new", xml(&rss("New", &item("Lamp", "", "Text"))));
    id
}

fn saved_texts(setup: &Setup) -> Vec<Value> {
    let saved = call(setup, "saved", json!({ "cursor": null }));
    let cards = saved["items"].as_array().unwrap().iter();
    let open = |card: &Value| {
        call(
            setup,
            "open_article",
            json!({ "id": card["id"], "asked": false }),
        )["blocks"]
            .clone()
    };
    cards.map(open).collect()
}

/// The app is closed after the search and after the replacement, and the window meanwhile.
#[test]
fn from_a_dead_address_to_another_one_and_back() {
    let setup = Setup::new();
    let old = with_a_dead_blog(&setup);
    let texts = saved_texts(&setup);
    let (id, link) = (json!({ "id": old }), setup.url("/new"));
    let replace = json!({ "id": old, "link": link });
    let found = call(&setup, "find_replacement", id.clone());
    assert_eq!(found["link"], link);

    // After a restart the site has to be asked again. The new server has another port, so it is one
    // that is silent, and the search says so without losing anything.
    let before = seen(&setup);
    let setup = setup.restart();
    assert_eq!(seen(&setup), before);
    let answer = setup.call("replace_feed", replace.clone());
    assert_eq!(answer, Err(json!("not_found")));
    assert!(setup.call("find_replacement", id).is_err());
    assert_eq!(seen(&setup), before);
    assert_eq!(saved_texts(&setup), texts);
}

const FOLDER: &str = "FEEDSTONE_REPLACE_TEST";

/// Not a test on its own: the process that the next test kills. It replaces and takes back until then.
#[test]
fn replaces_until_it_is_killed() {
    let Some(folder) = env::var_os(FOLDER) else {
        return;
    };
    let setup = Setup::open(Folder(folder.into()), || Ok(()));
    let old = with_a_dead_blog(&setup);
    let id = json!({ "id": old });
    call(
        &setup,
        "set_feed_important",
        json!({ "id": old, "important": true }),
    );
    let link = call(&setup, "find_replacement", id.clone())["link"].clone();
    for round in 0..100_000 {
        call(&setup, "replace_feed", json!({ "id": old, "link": link }));
        call(&setup, "undo_replace", id.clone());
        if round == 0 {
            fs::write(setup.folder.0.join("ready"), "").unwrap();
        }
    }
}

#[test]
fn a_crash_leaves_the_old_feed_or_the_new_one() {
    for wait in [0, 3, 7, 12, 20, 33] {
        let folder = Folder::new();
        let child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "replaces_until_it_is_killed"])
            .env(FOLDER, &folder.0)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut child = Killed(child);
        until("a feed was replaced and came back", || {
            assert_eq!(child.0.try_wait().unwrap(), None, "it ended early");
            folder.0.join("ready").exists()
        });
        sleep(Duration::from_millis(wait));
        drop(child);

        let setup = Setup::open(folder, || Ok(())).restart_offline();
        let feeds = feeds(&setup);
        assert_eq!(feeds.len(), 1, "{feeds:?}");
        let (feed, is_old) = (&feeds[0], feeds[0]["ownTitle"] == "Blog");
        assert_eq!(feed["important"], true);
        assert_eq!(!feed["stopped"].is_null(), is_old);
        // An important feed has its articles in Priority.
        let priority = json!({ "items": setup.home()["priority"] });
        assert_eq!(titles(&priority), [if is_old { "Harbour" } else { "Lamp" }]);
        let tree = call(&setup, "folders", json!({}));
        assert_eq!(tree.as_array().unwrap().len(), 1);
        assert_eq!(saved_texts(&setup).len(), 1);
    }
}

/// The user closes the window while the site is asked, and looks later.
#[test]
fn a_replacement_ends_while_the_window_is_closed() {
    let setup = Setup::new();
    let old = with_a_dead_blog(&setup);
    let (texts, before) = (saved_texts(&setup), seen(&setup));
    let id = json!({ "id": old });
    let link = text(&call(&setup, "find_replacement", id.clone())["link"]);
    hide(setup.app.handle());
    let changes = setup.changes();
    let replaced = call(&setup, "replace_feed", json!({ "id": old, "link": link }));
    assert_eq!(setup.changes(), changes);
    show(setup.app.handle()).unwrap();
    assert!(setup.changes() > changes, "the UI loads its lists again");
    assert_eq!(setup.titles(), ["Lamp"]);
    assert_eq!(saved_texts(&setup), texts);

    // The list has the new address and not the old one.
    let file = setup.folder.0.join("feeds.opml");
    setup.dialogs.agree(true);
    let ours = |include: bool| {
        setup.dialogs.choose(&file);
        call(&setup, "export_feeds", json!({ "includePrivate": include }));
        fs::read_to_string(&file).unwrap()
    };
    let new = replaced["feed"]["id"].clone();
    let written = ours(true);
    assert!(
        written.contains("/new\"") && !written.contains("/blog\""),
        "{written}"
    );

    call(&setup, "undo_replace", id);
    assert_eq!(seen(&setup), before);
    assert_eq!(feed(&setup, new.as_str().unwrap()), None);
    assert_eq!(setup.titles(), ["Harbour"]);
    let written = ours(true);
    assert!(
        written.contains("/blog\"") && !written.contains("/new\""),
        "{written}"
    );
}

/// Somebody bought the address. The user follows it all the same, and what they saved stays.
#[test]
fn follow_it_anyway_and_take_the_list_along() {
    let setup = Setup::new();
    let old = with_a_dead_blog(&setup);
    let texts = saved_texts(&setup);
    // One story is listed again, with the same title and another text and date.
    let lie = item("Harbour", "", "What the casino says")
        .replace(
            "<pubDate>",
            "<pubDate>Mon, 05 Jan 2026 10:00:00 GMT</pubDate><x>",
        )
        .replace("</pubDate><description>", "</x><description>");
    setup.serve(
        "/blog",
        xml(&rss("Casino", &(lie + &item("Roulette", "", "Text")))),
    );
    let retry = |accept: bool| setup.call("retry_feed", json!({ "id": old, "accept": accept }));
    assert_eq!(retry(false), Err(json!("other_feed")));
    let waits = feed(&setup, &old).unwrap();
    assert_eq!(waits["lastError"], "other_feed");
    assert!(waits["stopped"].is_object());
    assert_eq!(setup.titles(), ["Harbour"]);

    let works = retry(true).unwrap();
    assert_eq!(
        (&works["stopped"], &works["lastError"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(works["title"], "Blog", "the name that the user knows");
    assert_eq!(saved_texts(&setup), texts);
    let list = json!({ "list": { "type": "feed", "id": old }, "cursor": null });
    let page = call(&setup, "articles_in", list);
    let mut listed = titles(&page);
    listed.sort_unstable();
    assert_eq!(listed, ["Harbour", "Roulette"]);

    // A feed on this computer is at home, so it goes into the file only with the private ones.
    let file = setup.folder.0.join("feeds.opml");
    setup.dialogs.agree(true);
    setup.dialogs.choose(&file);
    call(&setup, "export_feeds", json!({ "includePrivate": true }));
    let report = import(&setup, &file);
    assert_eq!(
        (&report["added"], &report["present"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(saved_texts(&setup), texts);
}
