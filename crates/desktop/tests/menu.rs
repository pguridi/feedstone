//! The macOS menu bar, checked on the main thread: see `Cargo.toml`.

mod common;

use common::{Folder, call, options, read};
use serde_json::json;
use tauri::{
    App, WebviewWindowBuilder,
    menu::MenuItemKind,
    test::{MockRuntime, mock_builder},
};

fn main() {
    if !cfg!(target_os = "macos") {
        return;
    }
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
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    let mut settings = call(&window, "settings", json!({})).unwrap();
    for language in ["es", "pt", "en"] {
        settings["language"] = json!(language);
        call(&window, "save_settings", json!({ "settings": settings })).unwrap();
        assert_eq!(shown(&app), expected(language), "{language}");
    }
    settings["language"] = json!("pt");
    call(&window, "save_settings", json!({ "settings": settings })).unwrap();
    let again = start(local);
    feedstone_desktop::start(again.handle());
    assert_eq!(shown(&again), expected("pt"), "at the next start");

    // An app of a channel can also look for updates, right after "About".
    let updating = start("dev.feedstone.app");
    feedstone_desktop::start(updating.handle());
    let mut texts = expected("pt");
    let file = read("../../ui/src/locales/pt.json");
    texts.insert(2, file["menu"]["checkUpdates"].as_str().unwrap().into());
    assert_eq!(shown(&updating), texts);
    println!("test the_menu_follows_the_language_setting ... ok");
}

/// The texts of the menu bar, without its lines.
fn shown(app: &App<MockRuntime>) -> Vec<String> {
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
