//! Icons and thumbnails in the app.

mod common;

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use common::{Setup, item, rss};
use feedstone_desktop::{hide, show};
use serde_json::json;
use tauri::{App, Listener, test::MockRuntime};

/// How many times the UI was told of new pictures.
fn told(app: &App<MockRuntime>) -> Arc<AtomicUsize> {
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    app.listen("pictures-changed", move |event| {
        assert_eq!(event.payload(), "null", "the event says nothing");
        count.fetch_add(1, Ordering::SeqCst);
    });
    told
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
    let told = told(&setup.app);
    let told = || told.load(Ordering::SeqCst);
    let switch = |on: bool| {
        let mut settings = setup.call("settings", json!({})).unwrap();
        settings["list_pictures"] = json!(on);
        let args = json!({ "settings": settings });
        setup.call("save_settings", args).unwrap();
    };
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
