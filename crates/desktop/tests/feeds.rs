//! Feeds from the first link to their articles, through the commands and a local site.

mod common;

use std::{fs, thread, time::Duration};

use common::{Folder, Setup, html, item, rss, until, xml};
use serde_json::json;
use tauri::WebviewWindow;
use wiremock::ResponseTemplate;

#[test]
fn an_added_feed_shows_itself_and_its_articles() {
    let setup = Setup::new();
    setup.serve("/feed", xml(&rss("Pier", &item("Light", "", "Text"))));
    let page = "<link rel=alternate type='application/rss+xml' href='/feed'>";
    setup.serve("/", html(page));
    let added = setup.call("add_feed", json!({ "link": setup.url("/") }));
    let added = added.unwrap();
    assert_eq!(added["title"], "Pier");
    assert_eq!(added["important"], false);
    assert_eq!(added["lastError"], json!(null));
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([added])));
    assert_eq!(setup.titles(), ["Light"]);
    assert_eq!(setup.changes(), 1);
}

#[test]
fn a_feed_without_a_title_shows_only_its_domain() {
    let setup = Setup::new();
    setup.serve("/feed", xml(&rss("", &item("Light", "", "Text"))));
    let link = setup.url("/feed?token=secret");
    let added = setup.call("add_feed", json!({ "link": link })).unwrap();
    assert_eq!(added["title"], "127.0.0.1");
    let home = setup.call("home", json!({ "cursor": null })).unwrap();
    assert_eq!(home["rest"][0]["site"], "127.0.0.1");
    assert!(!format!("{added}{home}").contains("secret"));
}

#[test]
fn a_link_that_gives_no_feed_answers_only_with_a_code() {
    let setup = Setup::new();
    setup.serve("/page", html("<p>secret</p>"));
    setup.serve("/broken", ResponseTemplate::new(503));
    setup.serve("/private", ResponseTemplate::new(401));
    let site = |at| setup.url(at);
    for (link, code) in [
        ("nonsense".to_owned(), "invalid_link"),
        (String::new(), "invalid_link"),
        ("file:///etc/passwd".into(), "invalid_link"),
        ("javascript:alert(1)".into(), "invalid_link"),
        ("http://127.0.0.1:1/secret".into(), "blocked_address"),
        ("http://192.168.0.1/secret".into(), "blocked_address"),
        (site("/page"), "not_a_feed"),
        (site("/missing"), "not_found"),
        (site("/broken"), "server"),
        (site("/private"), "refused"),
    ] {
        let result = setup.call("add_feed", json!({ "link": link }));
        assert_eq!(result, Err(json!(code)), "{link}");
    }
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([])));
    assert_eq!(setup.changes(), 0);
}

#[test]
fn a_refresh_on_request_brings_what_is_new_and_tells_once() {
    let setup = Setup::new();
    for at in ["/a", "/b", "/c"] {
        setup.add(at, &rss(at, &item(&format!("{at} one"), "", "Text")));
    }
    let before = setup.changes();
    let two = item("/a one", "", "Text") + &item("/a two", "", "Text");
    setup.serve("/a", xml(&rss("/a", &two)));
    // One that fails does not stop the others.
    setup.serve("/b", ResponseTemplate::new(500));
    assert_eq!(setup.call("refresh", json!({})), Ok(json!(null)));
    let mut titles = setup.titles();
    titles.sort();
    assert_eq!(titles, ["/a one", "/a two", "/b one", "/c one"]);
    assert_eq!(setup.changes(), before + 1);
}

fn refresh(window: &WebviewWindow<tauri::test::MockRuntime>) {
    common::call(window, "refresh", json!({})).unwrap();
}

#[test]
fn refreshes_asked_for_together_fetch_a_feed_once_at_a_time() {
    let setup = Setup::new();
    let feed = rss("Slow", &item("Light", "", "Text"));
    setup.add("/slow", &feed);
    let slow = xml(&feed).set_delay(Duration::from_millis(500));
    setup.serve("/slow", slow);
    let before = setup.hits("/slow");
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| refresh(&setup.window));
        }
    });
    // The first one fetches. The others waited for it, and one of them may have asked too late.
    let fetched = setup.hits("/slow") - before;
    assert!((1..=2).contains(&fetched), "{fetched}");
}

#[test]
fn the_app_refreshes_by_itself_when_it_starts() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let store = setup.store();
    let feed = store.feeds().unwrap()[0].id;
    store.set_fetch_state(feed, &Default::default()).unwrap();
    let before = (setup.hits("/feed"), setup.changes());
    feedstone_desktop::start(setup.app.handle());
    until("the feed is fetched", || setup.hits("/feed") > before.0);
    until("the UI hears of it", || setup.changes() > before.1);

    // It is not due again, so nothing more happens.
    thread::sleep(Duration::from_millis(300));
    assert_eq!(setup.hits("/feed"), before.0 + 1);
    assert_eq!(setup.changes(), before.1 + 1);
}

#[test]
fn articles_survive_a_restart() {
    let mut setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let folder = std::mem::replace(&mut setup.folder, Folder::new());
    drop(setup);
    let again = Setup::open(folder, || Ok(()));
    assert_eq!(again.titles(), ["Light"]);
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_data() {
    use std::os::unix::fs::PermissionsExt;
    let parent = Folder::new();
    let setup = Setup::open(Folder(parent.0.join("new")), || Ok(()));
    setup.titles();
    let mode = |at: &std::path::Path| fs::metadata(at).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&setup.folder.0), 0o700);
    assert_eq!(mode(&setup.folder.0.join("feedstone.db")), 0o600);
}

#[test]
fn a_database_that_cannot_be_opened_is_reported_and_kept() {
    let folder = Folder::new();
    let file = folder.0.join("feedstone.db");
    let damaged = "This is not a database. ".repeat(100);
    fs::write(&file, &damaged).unwrap();
    let setup = Setup::open(folder, || Ok(()));
    feedstone_desktop::start(setup.app.handle());
    for (command, args) in [
        ("home", json!({ "cursor": null })),
        ("feeds", json!({})),
        ("settings", json!({})),
        ("refresh", json!({})),
        ("add_feed", json!({ "link": "https://a.example/" })),
        ("open_article", json!({ "id": "1" })),
    ] {
        assert_eq!(
            setup.call(command, args),
            Err(json!("storage")),
            "{command}"
        );
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged);

    // Whatever was wrong can be put right while the app runs.
    fs::rename(&file, setup.folder.0.join("moved")).unwrap();
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([])));
}
