//! Feeds from the first link to their articles, through the commands and a local site.

use std::{
    fs, thread,
    time::{Duration, Instant},
};

use crate::common::{Folder, Setup, call, html, item, options, rss, until, xml};
use feedstone_core::store::{FeedError, FetchState, Store};
use feedstone_desktop::{Options, icon_chosen};
use jiff::{SignedDuration, Timestamp};
use serde_json::json;
use tauri::{
    App, WebviewWindow, WebviewWindowBuilder,
    menu::MenuEvent,
    test::{MockRuntime, mock_builder},
};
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
    let home = setup.home();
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
            scope.spawn(|| call(&setup.window, "refresh", json!({})).unwrap());
        }
    });
    // The first one fetches. The others waited for it, and one of them may have asked too late.
    let fetched = setup.hits("/slow") - before;
    assert!((1..=2).contains(&fetched), "{fetched}");
}

fn app_with(options: Options) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = feedstone_desktop::build(mock_builder(), options).unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default());
    let window = window.build().unwrap();
    (app, window)
}

/// A script in the UI could ask without pause.
#[test]
fn a_second_click_at_once_starts_nothing() {
    // So long that a slow computer changes nothing.
    for (refresh_wait, count) in [(Duration::from_secs(3600), 1), (Duration::ZERO, 2)] {
        let folder = Folder::new();
        let options = Options {
            refresh_wait,
            ..options(&folder.0)
        };
        let (_app, window) = app_with(options);
        let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
        // It is refused before anything is sent, and each time counts.
        let link = "http://127.0.0.1:1/feed".parse().unwrap();
        let feed = store.add_feed(&link, "", None).unwrap();
        for _ in 0..2 {
            assert_eq!(call(&window, "refresh", json!({})), Ok(json!(null)));
        }
        assert_eq!(store.fetch_state(feed).unwrap().failures, count);
    }
}

/// Clicks in the window and in the menu of the icon count together.
#[test]
fn check_feeds_now_keeps_the_limit() {
    let folder = Folder::new();
    let options = Options {
        refresh_wait: Duration::from_secs(3600),
        ..options(&folder.0)
    };
    let (app, window) = app_with(options);
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    // It is refused before anything is sent, and each time counts.
    let link = "http://127.0.0.1:1/feed".parse().unwrap();
    let feed = store.add_feed(&link, "", None).unwrap();
    let failures = || store.fetch_state(feed).unwrap().failures;
    let id = "icon-refresh".into();
    icon_chosen(app.handle(), MenuEvent { id });
    until("the icon refreshes", || failures() == 1);
    assert_eq!(call(&window, "refresh", json!({})), Ok(json!(null)));
    assert_eq!(failures(), 1);
}

/// Otherwise "Try again" would answer that all is well, and nothing would have run.
#[test]
fn after_an_error_a_second_click_runs() {
    let folder = Folder::new();
    let options = Options {
        refresh_wait: Duration::from_secs(3600),
        ..options(&folder.0)
    };
    let (_app, window) = app_with(options);
    let file = folder.0.join("feedstone.db");
    let store = Store::open(&file).unwrap();
    // It is refused before anything is sent, and each time counts.
    let link = "http://127.0.0.1:1/feed".parse().unwrap();
    let feed = store.add_feed(&link, "", None).unwrap();
    // Opens the database. Otherwise that fails, before the click counts.
    call(&window, "feeds", json!({})).unwrap();
    let refresh = || call(&window, "refresh", json!({}));
    let change = |sql: &str| {
        let conn = rusqlite::Connection::open(&file).unwrap();
        conn.execute_batch(sql).unwrap();
    };
    change("ALTER TABLE subscription RENAME TO away");
    assert_eq!(refresh(), Err(json!("storage")));
    change("ALTER TABLE away RENAME TO subscription");
    assert_eq!(refresh(), Ok(json!(null)));
    assert_eq!(store.fetch_state(feed).unwrap().failures, 1);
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
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "Text")));
    let again = setup.restart();
    assert_eq!(again.titles(), ["Light"]);
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_data() {
    use std::os::unix::fs::PermissionsExt;
    let parent = Folder::new();
    let setup = Setup::open(Folder::of_another(parent.0.join("new")), || Ok(()));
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
        ("home", json!({ "cursor": null, "isBehind": false })),
        ("feeds", json!({})),
        ("settings", json!({})),
        ("refresh", json!({})),
        ("add_feed", json!({ "link": "https://a.example/" })),
        ("open_article", json!({ "id": "1", "asked": true })),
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

/// What a feed gives that cannot be reached: an answer that breaks off counts the same.
fn unreachable() -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("content-encoding", "zstd")
}

/// An app with a feed at each path, and the states of these feeds in the same order.
fn feeds(paths: &[&str]) -> (Setup, impl Fn(&Setup) -> Vec<FetchState>) {
    let setup = Setup::new();
    let ids: Vec<_> = paths
        .iter()
        .map(|at| setup.add(at, &rss(at, &item(at, "", "Text"))))
        .map(|id| id.parse().unwrap())
        .collect();
    let states = move |setup: &Setup| {
        let store = setup.store();
        let states = ids.iter().map(|id| store.fetch_state(*id).unwrap());
        states.collect()
    };
    (setup, states)
}

fn minutes_left(state: &FetchState) -> i64 {
    let left = state.next_at.unwrap().duration_since(Timestamp::now());
    (left + SignedDuration::from_secs(30)).as_mins()
}

#[test]
fn being_offline_is_no_failure_of_a_feed() {
    let (setup, states) = feeds(&["/a", "/b"]);
    for at in ["/a", "/b"] {
        setup.serve(at, unreachable());
    }
    for _ in 0..3 {
        setup.call("refresh", json!({})).unwrap();
        for state in states(&setup) {
            assert_eq!(state.last_error, Some(FeedError::Network));
            assert_eq!((state.failures, minutes_left(&state)), (0, 5));
        }
    }
}

#[test]
fn a_dead_feed_waits_longer_each_time_also_when_only_it_is_due() {
    let (setup, states) = feeds(&["/dead", "/alive"]);
    setup.serve("/dead", unreachable());
    let late =
        ResponseTemplate::new(200).set_body_string(rss("/alive", &item("/alive", "", "Text")));
    setup.serve("/alive", late.set_delay(Duration::from_millis(500)));
    setup.call("refresh", json!({})).unwrap();
    // Feeds are in the order in which they were added.
    let dead = setup.store().feeds().unwrap()[0].id;
    assert_eq!(states(&setup)[0].failures, 1);
    // It failed before any feed was reached, so it gets one early try.
    assert_eq!(minutes_left(&states(&setup)[0]), 5);

    // Not its first failure any more: another one so soon would count as the same.
    let state = FetchState {
        next_at: None,
        failures: 2,
        ..states(&setup)[0].clone()
    };
    setup.store().set_fetch_state(dead, &state).unwrap();
    let before = setup.hits("/alive");
    feedstone_desktop::start(setup.app.handle());
    until("it fails again", || states(&setup)[0].failures == 3);
    until("the refresh ends", || {
        minutes_left(&states(&setup)[0]) == 120
    });
    // The other one was reached a moment ago, so nobody has to ask it whether this computer is online.
    assert_eq!(setup.hits("/alive"), before);
    assert_eq!(states(&setup)[1].failures, 0);
}

#[test]
fn a_feed_that_asked_for_a_pause_gets_it_also_on_request() {
    let (setup, states) = feeds(&["/busy", "/other"]);
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "3600");
    setup.serve("/busy", busy);
    let before = setup.hits("/busy");
    let refresh = || assert_eq!(setup.call("refresh", json!({})), Ok(json!(null)));
    // Both are on one host, so the pause can come before the other one had its turn.
    refresh();
    let other = setup.hits("/other");
    refresh();
    refresh();
    let added = setup.call("add_feed", json!({ "link": setup.url("/busy") }));
    assert_eq!(added.unwrap()["title"], "/busy");
    assert_eq!(setup.hits("/busy"), before + 1);
    assert_eq!(setup.hits("/other"), other + 2);
    assert_eq!(minutes_left(&states(&setup)[0]), 60);
}

#[test]
fn new_articles_are_told_before_a_slow_feed_ends() {
    let (setup, _) = feeds(&["/quick", "/slow"]);
    let two = item("/quick", "", "Text") + &item("New", "", "Text");
    setup.serve("/quick", xml(&rss("/quick", &two)));
    let slow = rss("/slow", &item("/slow", "", "Text"));
    setup.serve("/slow", xml(&slow).set_delay(Duration::from_secs(7)));
    let before = setup.changes();
    let start = Instant::now();
    thread::scope(|scope| {
        let refresh = scope.spawn(|| call(&setup.window, "refresh", json!({})).unwrap());
        until("the UI hears of it", || setup.changes() > before);
        assert!(start.elapsed() < Duration::from_secs(6));
        assert!(!refresh.is_finished());
        assert!(setup.titles().contains(&"New".to_owned()));
    });
    // Once for the new article and once at the end, not for every look.
    assert_eq!(setup.changes(), before + 2);
}

#[test]
fn adding_a_feed_never_waits_for_a_refresh() {
    let (setup, _) = feeds(&["/slow"]);
    let feed = rss("/slow", &item("/slow", "", "Text"));
    setup.serve("/slow", xml(&feed).set_delay(Duration::from_secs(3)));
    setup.serve("/new", xml(&rss("New", "")));
    let before = setup.hits("/slow");
    thread::scope(|scope| {
        let refresh = scope.spawn(|| call(&setup.window, "refresh", json!({})).unwrap());
        until("the refresh runs", || setup.hits("/slow") > before);
        for (at, title) in [("/slow", "/slow"), ("/new", "New")] {
            let added = setup.call("add_feed", json!({ "link": setup.url(at) }));
            assert_eq!(added.unwrap()["title"], title);
        }
        assert!(!refresh.is_finished());
    });
    // The feed that is being fetched was not fetched a second time.
    assert_eq!(setup.hits("/slow"), before + 1);
}

#[test]
fn a_stopped_feed_is_asked_again_when_the_user_wants() {
    let (setup, states) = feeds(&["/feed"]);
    let store = setup.store();
    let feed = store.feeds().unwrap()[0].id;
    let stopped = FetchState {
        failures: 12,
        last_error: Some(FeedError::Gone),
        stopped_at: Some(Timestamp::now()),
        next_at: Some(Timestamp::now() + SignedDuration::from_hours(24)),
        ..FetchState::default()
    };
    store.set_fetch_state(feed, &stopped).unwrap();
    let serve = |title: &str| {
        let feed = rss("Sold", &item(title, "", "Text"));
        setup.serve("/feed", ResponseTemplate::new(200).set_body_string(feed));
    };
    let retry = |accept: bool| {
        let before = setup.changes();
        let answer = setup.call("retry_feed", json!({ "id": feed, "accept": accept }));
        assert!(
            setup.changes() > before,
            "also a failure changes what is shown"
        );
        answer
    };
    setup.serve("/feed", ResponseTemplate::new(404));
    assert_eq!(retry(false), Err(json!("not_found")));
    serve("Casino");
    assert_eq!(retry(false), Err(json!("other_feed")));
    assert_eq!(setup.titles(), ["/feed"]);
    let info = retry(true).unwrap();
    assert_eq!(
        (&info["id"], &info["stopped"]),
        (&json!(feed), &json!(null))
    );
    assert_eq!(setup.titles().len(), 2);
    assert_eq!(states(&setup)[0].stopped_at, None);
}
