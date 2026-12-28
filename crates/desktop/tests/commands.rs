//! Calls commands the way the UI does, through Tauri's own permission checks.

mod common;

use common::{Folder, call, call_from, options};
use serde_json::{Value, json};
use tauri::{
    WebviewWindow, WebviewWindowBuilder,
    test::{MockRuntime, mock_builder},
};

type Window = WebviewWindow<MockRuntime>;

fn window(label: &str) -> ((tauri::App<MockRuntime>, Folder), Window) {
    let folder = Folder::new();
    let app = feedstone_desktop::build(mock_builder(), options(&folder.0)).unwrap();
    let window = WebviewWindowBuilder::new(&app, label, Default::default())
        .build()
        .unwrap();
    ((app, folder), window)
}

fn is_refused(result: Result<Value, Value>) -> bool {
    matches!(result, Err(Value::String(message)) if message.contains("not allowed"))
}

#[test]
fn the_main_window_reaches_every_command() {
    let (_app, window) = window("main");
    let settings = call(&window, "settings", json!({})).unwrap();
    let ok = [
        ("home", json!({ "cursor": null })),
        ("saved", json!({ "cursor": null })),
        ("more_priority", json!({})),
        ("feeds", json!({})),
        ("refresh", json!({})),
        ("save_settings", json!({ "settings": settings })),
        ("update_info", json!({})),
    ];
    for (command, args) in ok {
        let result = call(&window, command, args);
        assert!(result.is_ok(), "{command}: {result:?}");
    }
    // Nothing is stored yet, so these answer with a code.
    let id = "01941f29-7c00-7000-8000-000000000000";
    let link = json!({ "articleId": id, "link": 0, "url": "https://a.example/" });
    let codes = [
        (
            "open_article",
            json!({ "id": id, "asked": true }),
            "not_found",
        ),
        ("set_done", json!({ "id": id, "done": true }), "not_found"),
        ("set_saved", json!({ "id": id, "saved": true }), "not_found"),
        ("open_original", json!({ "id": id }), "not_found"),
        ("open_link", link, "not_found"),
        ("remove_feed", json!({ "id": id }), "not_found"),
        ("restore_feed", json!({ "id": id }), "not_found"),
        (
            "set_feed_important",
            json!({ "id": id, "important": true }),
            "not_found",
        ),
        ("add_feed", json!({ "link": "nonsense" }), "invalid_link"),
        // A local build takes no updates.
        ("check_for_updates", json!({}), "unavailable"),
        ("restart_to_update", json!({}), "unavailable"),
    ];
    for (command, args, code) in codes {
        assert_eq!(call(&window, command, args), Err(json!(code)), "{command}");
    }
}

#[test]
fn another_window_is_refused() {
    let (_app, window) = window("other");
    assert!(is_refused(call(&window, "settings", json!({}))));
}

#[test]
fn a_remote_page_in_the_main_window_is_refused() {
    let (_app, window) = window("main");
    let result = call_from(&window, "https://evil.example/", "settings", json!({}));
    assert!(is_refused(result));
}

#[test]
fn undeclared_and_built_in_commands_are_refused() {
    let (_app, window) = window("main");
    let commands = [
        "delete_everything",
        "plugin:event|emit",
        "plugin:window|close",
        "plugin:webview|create_webview_window",
        "plugin:fs|read_file",
        "plugin:shell|open",
        "plugin:opener|open_url",
        "plugin:http|fetch",
        "plugin:updater|check",
    ];
    for command in commands {
        let result = call(&window, command, json!({}));
        assert!(result.is_err(), "{command}: {result:?}");
    }
}

#[test]
fn reader_settings_outside_the_limits_are_clamped() {
    let (_app, window) = window("main");
    let mut settings = call(&window, "settings", json!({})).unwrap();
    settings["reader"]["size"] = json!(1000);
    settings["reader"]["width"] = json!(-1);
    settings["reader"]["spacing"] = json!(9.5);
    let saved = call(&window, "save_settings", json!({ "settings": settings })).unwrap();
    assert_eq!(saved["reader"]["size"], json!(26.0));
    assert_eq!(saved["reader"]["width"], json!(48.0));
    assert_eq!(saved["reader"]["spacing"], json!(2.0));
}
