//! The macOS menu bar, checked on the main thread: see `Cargo.toml`.

mod common;

use std::{process, sync::mpsc, thread};

use common::{Folder, call, options, read, until};
use feedstone_core::{
    settings::{Language, Settings},
    store::Store,
};
use serde_json::json;
use tauri::{
    AppHandle, Manager,
    menu::{Menu, MenuItemKind},
    test::{MockRuntime, mock_builder},
};

fn main() {
    if cfg!(target_os = "macos") {
        common::run_on_main_thread("the_menus_follow_the_language", menus);
    }
}

fn menus() {
    let folder = Folder::new();
    let start = |identifier: &str| {
        let builder = feedstone_desktop::with_menu(mock_builder());
        let mut context = feedstone_desktop::context();
        context.config_mut().identifier = identifier.into();
        feedstone_desktop::build_as(builder, options(&folder.0), context).unwrap()
    };
    let local = "dev.feedstone.app.local";
    let app = start(local);
    assert!(app.menu().is_some(), "the app starts with a menu bar");

    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    let settings = Settings {
        language: Language::Pt,
        ..store.settings().unwrap()
    };
    store.save_settings(&settings).unwrap();
    let again = start(local);
    feedstone_desktop::start(again.handle());
    assert_eq!(shown(again.handle()), expected("pt"), "at the next start");

    // An app of a channel can also look for updates, right after "About".
    let updating = start("dev.feedstone.app");
    feedstone_desktop::start(updating.handle());
    let mut texts = expected("pt");
    let file = read("../../ui/src/locales/pt.json");
    texts.insert(2, file["menu"]["checkUpdates"].as_str().unwrap().into());
    assert_eq!(shown(updating.handle()), texts);

    // The menu of the icon, without the icon: that would be in the menu bar of whoever runs this.
    let icon_menu = feedstone_desktop::icon_menu(app.handle(), Language::En).unwrap();
    assert_eq!(items(&icon_menu), expected_of_icon("en", false));

    // The page saves while the main thread runs the app, which only does one thing a second here.
    let handle = app.handle().clone();
    thread::spawn(move || {
        let result = thread::spawn(move || {
            until("the window opens", || {
                handle.get_webview_window("main").is_some()
            });
            let window = handle.get_webview_window("main").unwrap();
            let mut settings = call(&window, "settings", json!({})).unwrap();
            for language in ["es", "en"] {
                settings["language"] = json!(language);
                call(&window, "save_settings", json!({ "settings": settings })).unwrap();
                let (send, texts) = mpsc::channel();
                let app = handle.clone();
                let look = move || send.send(shown(&app)).unwrap();
                handle.run_on_main_thread(look).unwrap();
                assert_eq!(texts.recv().unwrap(), expected(language), "{language}");
            }
            println!("test the_menu_follows_the_language_setting ... ok");
            for (language, plays) in [("es", true), ("pt", false)] {
                settings["language"] = json!(language);
                call(&window, "save_settings", json!({ "settings": settings })).unwrap();
                call(&window, "set_playing", json!({ "playing": plays })).unwrap();
                let (send, texts) = mpsc::channel();
                let menu = icon_menu.clone();
                let look = move || send.send(items(&menu)).unwrap();
                handle.run_on_main_thread(look).unwrap();
                assert_eq!(texts.recv().unwrap(), expected_of_icon(language, plays));
            }
            println!("test the_menu_of_the_icon_follows_the_language ... ok");
        });
        let is_wrong = result.join().is_err();
        drop(folder);
        // The app would run for good.
        process::exit(is_wrong.into());
    });
    app.run(|_, _| {});
}

/// The texts of the menu bar, without its lines.
fn shown(app: &AppHandle<MockRuntime>) -> Vec<String> {
    let mut texts = Vec::new();
    for menu in app.menu().unwrap().items().unwrap() {
        let menu = menu.as_submenu_unchecked();
        texts.push(menu.text().unwrap());
        for item in menu.items().unwrap() {
            // A standard item brings its own shortcut and action.
            texts.push(match item {
                MenuItemKind::Predefined(item) => item.text().unwrap(),
                MenuItemKind::MenuItem(item) if item.id() == "check-updates" => {
                    item.text().unwrap()
                }
                _ => panic!("not a standard item"),
            });
        }
    }
    texts.retain(|text| !text.is_empty());
    texts
}

/// The texts of the menu of the icon, and whether each can be chosen.
fn items(menu: &Menu<MockRuntime>) -> Vec<(String, bool)> {
    let items = menu.items().unwrap().into_iter();
    let items = items.filter_map(|item| item.as_menuitem().cloned());
    items
        .map(|item| (item.text().unwrap(), item.is_enabled().unwrap()))
        .collect()
}

/// The same, from the file of a language, when no update is ready.
fn expected_of_icon(language: &str, plays: bool) -> Vec<(String, bool)> {
    let file = read(&format!("../../ui/src/locales/{language}.json"));
    let item = |key: &str| {
        let text = file["tray"][key].as_str().unwrap();
        (
            text.replace("{{name}}", "feedstone Local"),
            key != "pause" || plays,
        )
    };
    ["open", "refresh", "pause", "quit"].map(item).into()
}

/// The same texts, from the file of a language.
fn expected(language: &str) -> Vec<String> {
    let file = read(&format!("../../ui/src/locales/{language}.json"));
    let keys = [
        "about",
        "services",
        "hide",
        "hideOthers",
        "showAll",
        "quit", // app
        "edit",
        "undo",
        "redo",
        "cut",
        "copy",
        "paste",
        "selectAll", // Edit
        "window",
        "minimize",
        "zoom",
        "fullScreen",
        "closeWindow", // Window
    ];
    let texts = keys.map(|key| file["menu"][key].as_str().unwrap().to_owned());
    let name = read("tauri.conf.json")["productName"]
        .as_str()
        .unwrap()
        .to_owned();
    [name].into_iter().chain(texts).collect()
}
