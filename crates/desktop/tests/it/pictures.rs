//! Icons and thumbnails through the life of the app: nobody opens a feed or clicks anything for them.

/// For a database of the version before.
#[allow(dead_code)]
#[path = "../../../core/tests/it/common/mod.rs"]
mod library;

use std::{
    collections::HashSet,
    env, fs,
    net::SocketAddr,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::common::{
    Answers, Folder, Killed, Running, Setup, call, item, new_server, options, rss, save, until,
};
use crate::web::{self, Web};
use feedstone_core::{
    extract::metadata::Origin,
    store::{FetchState, Saved, Store},
};
use feedstone_desktop::{Options, hide, is_shown, show};
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use serde_json::{Value, json};
use tauri::{AppHandle, Listener, WebviewWindow, test::MockRuntime};

/// How many times the UI was told of new pictures.
fn told(app: &AppHandle<MockRuntime>) -> Arc<AtomicUsize> {
    hears(app, "pictures-changed")
}

/// How many times this event came.
fn hears(app: &AppHandle<MockRuntime>, event: &str) -> Arc<AtomicUsize> {
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    app.listen(event, move |event| {
        assert_eq!(event.payload(), "null", "the event says nothing");
        count.fetch_add(1, Ordering::SeqCst);
    });
    told
}

fn database(folder: &Folder) -> Connection {
    Connection::open(folder.0.join("feedstone.db")).unwrap()
}

fn store(folder: &Folder) -> Store {
    Store::open(&folder.0.join("feedstone.db")).unwrap()
}

/// Follows sites that are not due, so that no refresh asks them.
fn library(folder: &Folder, web: &Web, sites: std::ops::Range<u32>) {
    let store = store(folder);
    for number in sites {
        let host = web.site(number);
        let feed = format!("http://{host}/feed").parse().unwrap();
        let site = format!("http://{host}/").parse().unwrap();
        let id = store.add_feed(&feed, &host, Some(&site)).unwrap();
        let mut story = library::item(id, &host);
        story.link = Some(format!("http://{host}/story").parse().unwrap());
        story.origin = Some(site);
        story.metadata.image = library::sourced(
            format!("http://{host}/photo.png").parse().unwrap(),
            Origin::Feed,
        );
        store.save_item(story).unwrap();
        let state = FetchState {
            next_at: Some(Timestamp::now() + SignedDuration::from_hours(10)),
            ..FetchState::default()
        };
        store.set_fetch_state(id, &state).unwrap();
    }
}

/// Follows a site that is due and does not answer, so that the first refresh does not end.
fn hold_the_first_refresh(folder: &Folder, web: &Web) {
    let link = format!("http://{}/feed", web.site(900));
    let link = link.parse().unwrap();
    store(folder).add_feed(&link, "Slow", None).unwrap();
    web.hold(Some("site900.example/feed"));
}

fn app_on(folder: &Folder, web: &Web) -> Options {
    Options {
        fetcher: web.fetcher(),
        ..options(&folder.0)
    }
}

/// An app that only does what commands ask for. It refreshes nothing by itself.
fn without_refreshes(folder: Folder, web: &Web) -> Setup {
    Setup::with(folder, web.fetcher(), new_server(), || Ok(()))
}

/// An app with these sites that has done all there is to do, so that only a command can bring something.
fn quiet(web: &Web, sites: std::ops::Range<u32>) -> Setup {
    let folder = Folder::new();
    let count = sites.len();
    library(&folder, web, sites);
    let app = without_refreshes(folder, web);
    wait_for_icons(&app.window, count);
    wait_for_thumbnails(&app.window, count);
    app
}

/// As if no feed had got an icon yet.
fn forget_icons(app: &Setup) {
    let database = database(&app.folder);
    database.execute("DELETE FROM feed_icon", []).unwrap();
}

/// Lets the feed of site 0 stop, puts the one that its site names now in its place, and waits for the icon
/// of that one. Gives the ID of the old one.
fn replace_site_0(app: &Setup, web: &Web) -> String {
    let link = format!("http://{}/feed", web.site(1));
    let names = format!("<link rel=alternate type=application/rss+xml href={link}>");
    web.serve("site0.example/", "text/html", names);
    let store = app.store();
    let old = store.feeds().unwrap()[0].id;
    let stopped = FetchState {
        stopped_at: Some(Timestamp::now()),
        ..FetchState::default()
    };
    store.set_fetch_state(old, &stopped).unwrap();
    let (id, before) = (old.to_string(), icons(&app.window));
    let found = app.call("find_replacement", json!({ "id": id })).unwrap();
    assert_eq!(found["link"], link);
    app.call("replace_feed", json!({ "id": id, "link": link }))
        .unwrap();
    until("the new icon is there", || {
        let icons = icons(&app.window);
        icons.len() == 1 && icons != before
    });
    id
}

/// The files that feeds or cards name.
fn files(all: &Value, name: &str) -> Vec<String> {
    let all = all.as_array().unwrap().iter();
    all.filter_map(|one| Some(one[name].as_str()?.to_owned()))
        .collect()
}

fn icons(window: &WebviewWindow<MockRuntime>) -> Vec<String> {
    files(&call(window, "feeds", json!({})).unwrap(), "icon")
}

fn thumbnails(window: &WebviewWindow<MockRuntime>) -> Vec<String> {
    let home = call(window, "home", json!({ "cursor": null, "isBehind": false })).unwrap();
    files(&home["rest"], "thumbnail")
}

fn wait_for_thumbnails(window: &WebviewWindow<MockRuntime>, count: usize) {
    until("the thumbnails are there", || {
        thumbnails(window).len() == count
    });
}

fn wait_for_icons(window: &WebviewWindow<MockRuntime>, count: usize) {
    until("the icons are there", || icons(window).len() == count);
}

#[test]
fn an_old_library_gets_its_icons_without_a_click_or_a_refresh() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..100);
    let database = database(&folder);
    database.execute_batch(library::BACK_TO_VERSION_13).unwrap();
    drop(database);

    let start = Instant::now();
    let app = Running::start(app_on(&folder, &web));
    let told = told(&app.app);
    wait_for_icons(&app.window, 100);
    println!("100 icons after {:?}", start.elapsed());
    let icons = icons(&app.window);
    assert_eq!(icons.iter().collect::<HashSet<_>>().len(), 100);
    for icon in &icons {
        assert!(folder.0.join("pictures").join(icon).exists());
    }
    wait_for_thumbnails(&app.window, 100);
    println!("100 thumbnails after {:?}", start.elapsed());
    until("the UI hears of them", || told.load(Ordering::SeqCst) > 0);
    let most = 2 + start.elapsed().as_secs() as usize / 10;
    assert!(told.load(Ordering::SeqCst) <= most, "not for each picture");
    assert_eq!(web.hits("/feed"), 0, "no feed was due");
    for asked in [".example/", "/icon.png", "/photo.png"] {
        assert_eq!(web.hits(asked), 100, "{asked}");
    }
}

#[test]
fn icons_come_while_the_window_is_closed() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..5);
    web.hold(Some(".example/"));
    let app = Running::start(app_on(&folder, &web));
    let told = told(&app.app);
    app.close();
    assert!(!is_shown(&app.app));
    web.hold(None);
    wait_for_icons(&app.window, 5);
    wait_for_thumbnails(&app.window, 5);
    assert_eq!(told.load(Ordering::SeqCst), 0, "nobody sees them");
    show(&app.app).unwrap();
    assert!(told.load(Ordering::SeqCst) > 0);
}

#[test]
fn a_new_feed_gets_its_icon_and_pictures() {
    let web = Web::new();
    let host = web.site(1);
    let app = without_refreshes(Folder::new(), &web);
    let link = json!({ "link": format!("http://{host}/feed") });
    app.call("add_feed", link).unwrap();
    wait_for_icons(&app.window, 1);
    wait_for_thumbnails(&app.window, 1);
}

#[test]
fn an_imported_list_gets_its_icons() {
    let folder = Folder::new();
    let web = Web::new();
    let feeds: String = (0..30)
        .map(|n| format!("<outline xmlUrl=\"http://{}/feed\"/>", web.site(n)))
        .collect();
    let file = folder.0.join("feeds.opml");
    let list = format!("<opml version=\"2.0\"><body>{feeds}</body></opml>");
    fs::write(&file, list).unwrap();
    let answers = Arc::new(Answers::default());
    answers.choose(&file);
    let app = Running::start(Options {
        dialogs: Some(answers),
        ..app_on(&folder, &web)
    });
    let report = app.call("import_feeds", json!({})).unwrap();
    assert_eq!(report["added"], 30);
    wait_for_icons(&app.window, 30);
    wait_for_thumbnails(&app.window, 30);
}

#[test]
fn a_feed_in_the_place_of_another_gets_its_own_icon() {
    let web = Web::new();
    let app = quiet(&web, 0..1);
    replace_site_0(&app, &web);
    assert_eq!(web.hits("site1.example/icon.png"), 1);
}

#[test]
fn a_feed_that_comes_back_after_a_replacement_gets_its_icon() {
    let web = Web::new();
    let app = quiet(&web, 0..1);
    let id = replace_site_0(&app, &web);
    web.home(0);
    forget_icons(&app);
    app.call("undo_replace", json!({ "id": id })).unwrap();
    wait_for_icons(&app.window, 1);
}

#[test]
fn a_feed_that_is_given_back_gets_its_icon() {
    let web = Web::new();
    let app = quiet(&web, 0..1);
    let id = json!({ "id": app.store().feeds().unwrap()[0].id.to_string() });
    app.call("remove_feed", id.clone()).unwrap();
    forget_icons(&app);
    app.call("restore_feed", id).unwrap();
    wait_for_icons(&app.window, 1);
}

#[test]
fn the_feeds_of_a_folder_that_is_given_back_get_their_icons() {
    let web = Web::new();
    let app = quiet(&web, 0..2);
    let folder = app.store().create_folder(None, "Sea").unwrap();
    for feed in app.store().feeds().unwrap() {
        let place = feed.id;
        app.store().move_node(place, Some(folder), None).unwrap();
    }
    let id = json!({ "id": folder.to_string() });
    app.call("remove_folder", id.clone()).unwrap();
    forget_icons(&app);
    app.call("restore_folder", id).unwrap();
    wait_for_icons(&app.window, 2);
}

#[test]
fn a_feed_that_is_tried_again_gets_its_icon() {
    let web = Web::new();
    let app = quiet(&web, 0..1);
    forget_icons(&app);
    let id = app.store().feeds().unwrap()[0].id.to_string();
    app.call("retry_feed", json!({ "id": id, "accept": false }))
        .unwrap();
    wait_for_icons(&app.window, 1);
}

/// Neither for a site that is slow, nor for the catch-up, which takes minutes in a large library and may fail.
#[test]
fn icons_come_at_the_start_whatever_else_goes_on() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..3);
    hold_the_first_refresh(&folder, &web);
    let database = database(&folder);
    database
        .execute_batch("ALTER TABLE search_row RENAME TO gone")
        .unwrap();
    let app = Running::start(app_on(&folder, &web));
    until("the icons are there", || icons(&app.window).len() >= 3);
    web.hold(None);
}

/// Before that it is not known whose pictures they may show.
#[test]
fn pictures_of_old_articles_come_when_the_catch_up_is_over() {
    let folder = Folder::new();
    let web = Web::new();
    // More than one step.
    library(&folder, &web, 0..60);
    hold_the_first_refresh(&folder, &web);
    let database = database(&folder);
    // No icon is due, so the run of the start ends at once.
    database
        .execute_batch(
            "UPDATE article SET pictures_of = NULL;
             INSERT INTO feed_icon (feed_id, next_at)
                 SELECT id, strftime('%Y-%m-%dT%H:%M:%S.000000000Z', 'now', '+10 hours') FROM feed;",
        )
        .unwrap();
    let app = Running::start(app_on(&folder, &web));
    until("the pictures are there", || web.hits("/photo.png") >= 60);
    assert_eq!(icons(&app.window).len(), 0);
    web.hold(None);
}

/// The refresh after sleep often finds no network yet.
#[test]
fn icons_that_found_no_network_come_with_the_next_refresh() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..10);
    web.set_offline(true);
    let app = Running::start(app_on(&folder, &web));
    app.call("refresh", json!({})).unwrap();
    assert_eq!(icons(&app.window).len(), 0);
    web.set_offline(false);
    app.call("refresh", json!({})).unwrap();
    wait_for_icons(&app.window, 10);
}

#[test]
fn a_refresh_does_not_wait_for_pictures() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..2);
    web.hold(Some(".example/"));
    let app = Running::start(app_on(&folder, &web));
    until("an icon is asked for", || web.hits(".example/") > 0);
    app.call("refresh", json!({})).unwrap();
    assert_eq!(web.hits("/feed"), 2);
    assert_eq!(icons(&app.window).len(), 0);
    web.hold(None);
    wait_for_icons(&app.window, 2);
}

#[test]
fn the_switch_holds_for_thumbnails_and_not_for_icons() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..5);
    {
        let store = store(&folder);
        let mut settings = store.settings().unwrap();
        settings.list_pictures = false;
        store.save_settings(&settings).unwrap();
    }
    let app = Running::start(app_on(&folder, &web));
    wait_for_icons(&app.window, 5);
    // A feed that comes now shows that the run went on to its end.
    let host = web.site(9);
    let link = json!({ "link": format!("http://{host}/feed") });
    app.call("add_feed", link).unwrap();
    wait_for_icons(&app.window, 6);
    assert_eq!(web.hits("/photo.png"), 0);

    save(&app.window, json!({ "list_pictures": true }));
    wait_for_thumbnails(&app.window, 6);
    save(&app.window, json!({ "list_pictures": false }));
    assert_eq!(thumbnails(&app.window).len(), 0);
    assert_eq!(icons(&app.window).len(), 6);
    save(&app.window, json!({ "list_pictures": true }));
    assert_eq!(thumbnails(&app.window).len(), 6, "at once");
    assert_eq!(web.hits("/photo.png"), 6);
}

/// On the site of somebody else, whose pages are read only when the user opens them.
#[test]
fn an_article_gets_the_picture_of_its_page_when_it_is_opened() {
    let web = Web::new();
    web.home(2);
    let entry = item("Elsewhere", "http://site2.example/story", "");
    let feed = rss(
        "Links",
        &format!("<link>http://links.example/</link>{entry}"),
    );
    web.serve("links.example/feed", "application/rss+xml", feed);
    let words = "<p>The harbour was quiet that morning, and nobody saw the boats leave.</p>";
    let page = format!(
        "<html><head><title>Elsewhere</title><meta property=og:image content=/photo.png></head>\
         <body><article><h1>Elsewhere</h1>{}</article></body></html>",
        words.repeat(12)
    );
    web.serve("site2.example/story", "text/html", page);
    let app = without_refreshes(Folder::new(), &web);
    let link = json!({ "link": "http://links.example/feed" });
    app.call("add_feed", link).unwrap();
    let home = app
        .call("home", json!({ "cursor": null, "isBehind": false }))
        .unwrap();
    let id = home["rest"][0]["id"].clone();
    assert_eq!(web.hits("/story"), 0);
    let open = json!({ "id": id, "asked": true });
    app.call("open_article", open).unwrap();
    wait_for_thumbnails(&app.window, 1);
    assert_eq!(web.hits("/story"), 1, "the page was there already");
}

/// Somebody emptied the folder, or a power cut did.
#[test]
fn a_file_that_is_gone_comes_back_after_the_next_start() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..2);
    let app = Running::start(app_on(&folder, &web));
    wait_for_icons(&app.window, 2);
    wait_for_thumbnails(&app.window, 2);
    let file = folder.0.join("pictures").join(&icons(&app.window)[0]);
    let stray = folder.0.join("pictures").join("0".repeat(64));
    fs::write(&stray, "old").unwrap();
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
    let opened = fs::File::options().write(true).open(&stray).unwrap();
    opened.set_modified(long_ago).unwrap();
    drop(opened);
    fs::remove_file(&file).unwrap();
    let _again = Running::start(app_on(&folder, &web));
    until("it is loaded again", || file.exists());
    assert!(!stray.exists(), "what nobody names goes");
}

const FOLDER: &str = "FEEDSTONE_PICTURES_TEST";
const SERVER: &str = "FEEDSTONE_PICTURES_SERVER";

/// Not a test on its own: the app that the next test kills.
#[test]
fn runs_until_it_is_killed() {
    let (Some(folder), Ok(server)) = (env::var_os(FOLDER), env::var(SERVER)) else {
        return;
    };
    let server: SocketAddr = server.parse().unwrap();
    let _app = Running::start(Options {
        fetcher: web::fetcher_to(server),
        ..options(folder.as_ref())
    });
    // It ends by itself when the other test does not kill it.
    thread::sleep(Duration::from_secs(60));
}

#[test]
fn an_app_that_is_killed_in_the_middle_goes_on_at_the_next_start() {
    let folder = Folder::new();
    let web = Web::new();
    library(&folder, &web, 0..30);
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "pictures::runs_until_it_is_killed"])
        .env(FOLDER, &folder.0)
        .env(SERVER, web.address.to_string())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let child = Killed(child);
    until("the first icons are asked for", || {
        web.hits("/icon.png") >= 8
    });
    drop(child);
    let store = store(&folder);
    let icons = || {
        let feeds = store.feed_infos().unwrap();
        feeds.iter().filter(|feed| feed.icon.is_some()).count()
    };
    let before = icons();
    let asked = web.hits("/icon.png");
    let app = Running::start(app_on(&folder, &web));
    wait_for_icons(&app.window, 30);
    assert_eq!(web.hits("/icon.png"), asked + 30 - before, "none twice");
}

#[test]
fn the_pictures_of_cards_come_without_the_list() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("One", "", "Text")));
    let id = setup.article("One");
    let ids = json!([id, "01941f29-7c00-7000-8000-000000000000", "../x", ""]);
    let answer = setup.call("pictures", json!({ "articleIds": ids }));
    let expected = json!([{ "id": id, "site": "Pier", "icon": null, "thumbnail": null }]);
    assert_eq!(answer, Ok(expected));
    // A script in the UI may ask for anything.
    let many = json!({ "articleIds": vec!["' OR 1"; 100_000] });
    assert_eq!(setup.call("pictures", many), Ok(json!([])));
}

#[test]
fn the_switch_tells_of_pictures_and_a_hidden_window_hears_it_once() {
    let setup = Setup::new();
    let told = told(setup.app.handle());
    let told = || told.load(Ordering::SeqCst);
    let switch = |on: bool| save(&setup.window, json!({ "list_pictures": on }));
    switch(true);
    assert_eq!(told(), 0, "it was on");
    switch(false);
    assert_eq!(told(), 1);
    hide(setup.app.handle());
    switch(true);
    switch(false);
    assert_eq!(told(), 1);
    show(setup.app.handle()).unwrap();
    assert_eq!(told(), 2);
    assert_eq!(setup.changes(), 0, "no list is loaded for it");
}

/// Site 0 with so many articles, the oldest first, each with a picture of its own. The newest have theirs.
fn long_feed(web: &Web, count: u32) -> (Setup, Vec<String>) {
    let folder = Folder::new();
    library(&folder, web, 0..1);
    let store = store(&folder);
    let feed = store.feeds().unwrap()[0].id;
    let add = |number: u32| {
        let mut story = library::item(feed, &format!("{number}"));
        let address = format!("site0.example/{number}.png");
        web.photo(&address, number);
        story.link = Some(format!("http://site0.example/{number}").parse().unwrap());
        let picture = format!("http://{address}").parse().unwrap();
        story.metadata.image = library::sourced(picture, Origin::Feed);
        match store.save_item(story).unwrap() {
            Saved::Created(id) => id.to_string(),
            other => panic!("{other:?}"),
        }
    };
    let ids = (0..count).map(add).collect();
    drop(store);
    let app = without_refreshes(folder, web);
    until("the newest have theirs", || web.hits("/icon.png") == 1);
    until("the newest have theirs", || shown(&app, &ids).len() == 20);
    (app, ids)
}

/// The thumbnails that these cards have.
fn shown(app: &Setup, ids: &Vec<String>) -> Vec<String> {
    let cards = app.call("pictures", json!({ "articleIds": ids })).unwrap();
    files(&cards, "thumbnail")
}

#[test]
fn an_older_article_gets_its_picture_when_the_user_scrolls_to_it() {
    let web = Web::new();
    let (app, ids) = long_feed(&web, 40);
    let view = hears(app.app.handle(), "in-view-changed");
    let see = |ids: &[String]| {
        app.call("pictures_in_view", json!({ "articleIds": ids }))
            .unwrap()
    };
    let start = Instant::now();
    let now = see(&ids[..12]);
    assert_eq!(now.as_array().unwrap().len(), 12);
    assert_eq!(files(&now, "thumbnail").len(), 0);
    until("those in view have theirs", || {
        shown(&app, &ids).len() == 32
    });
    until("the UI hears of them", || view.load(Ordering::SeqCst) > 0);
    assert!(start.elapsed() < Duration::from_secs(8), "soon");
    assert_eq!(files(&see(&ids[..12]), "thumbnail").len(), 12, "at once");
    assert_eq!(web.hits("/0.png"), 1);
}

/// A script in the UI may name anything.
#[test]
fn of_what_the_ui_says_is_in_view_only_50_cards_count() {
    let web = Web::new();
    let (app, ids) = long_feed(&web, 80);
    let see = |ids: Value| app.call("pictures_in_view", json!({ "articleIds": ids }));
    assert_eq!(see(json!(vec!["' OR 1"; 100_000])), Ok(json!([])));
    let junk = json!(["", "../x", "01941f29-7c00-7000-8000-000000000000", ids[0]]);
    assert_eq!(see(junk).unwrap().as_array().unwrap().len(), 1);
    until("the one card has its own", || shown(&app, &ids).len() == 21);
    let mut many = vec!["x".to_owned(); 48];
    many.extend(ids[1..60].iter().cloned());
    assert_eq!(see(json!(many)).unwrap().as_array().unwrap().len(), 2);
    until("two more have theirs", || shown(&app, &ids).len() == 23);
    // This one comes last, so the others would be there.
    see(json!([ids[59]])).unwrap();
    until("the last has its own", || web.hits("/59.png") == 1);
    assert_eq!(web.hits("/3.png"), 0);
}
