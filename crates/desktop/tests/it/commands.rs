//! Calls commands the way the UI does, through Tauri's own permission checks.

use std::{sync::mpsc, time::Duration};

use crate::common::{Folder, call, call_from, options, request};
use serde_json::{Value, json};
use tauri::{
    Webview, WebviewWindow, WebviewWindowBuilder,
    ipc::InvokeResponse,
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
        ("home", json!({ "cursor": null, "isBehind": false })),
        ("saved", json!({ "cursor": null })),
        ("more_priority", json!({})),
        ("feeds", json!({})),
        ("refresh", json!({})),
        ("save_settings", json!({ "settings": settings })),
        ("update_info", json!({})),
        ("unread", json!({})),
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

/// Nothing is stored, and no dialog is answered. Nothing here may reach the network.
#[test]
fn the_commands_of_feeds_and_folders_answer_with_data_or_a_code() {
    let (_app, window) = window("main");
    let id = "01941f29-7c00-7000-8000-000000000000";
    let folder = json!({ "type": "folder", "id": id });
    let feed = json!({ "type": "feed", "id": id });
    let not_found = || Err(json!("not_found"));
    for (command, args, expected) in [
        ("article_versions", json!({ "id": id }), not_found()),
        ("article_versions", json!({ "id": "../x" }), not_found()),
        (
            "open_version",
            json!({ "id": id, "version": id }),
            not_found(),
        ),
        (
            "compare_versions",
            json!({ "id": id, "from": null, "to": null }),
            not_found(),
        ),
        (
            "compare_versions",
            json!({ "id": id, "from": "../x", "to": null }),
            not_found(),
        ),
        ("show_newest", json!({ "id": id }), not_found()),
        ("show_newest", json!({ "id": "../x" }), not_found()),
        ("find_podcasts", json!({ "text": " " }), Ok(json!([]))),
        // No ID of the catalogue is a UUID, and none of these is one of the catalogue.
        ("follow_catalogue", json!({ "ids": [] }), Ok(json!(0))),
        (
            "follow_catalogue",
            json!({ "ids": [id, "", "../x", "' OR 1", "https://a.example/feed"] }),
            Ok(json!(0)),
        ),
        (
            "follow_catalogue",
            json!({ "ids": vec!["nonsense"; 10_000] }),
            Ok(json!(0)),
        ),
        ("look_at_catalogue", json!({ "id": id }), not_found()),
        (
            "look_at_catalogue",
            json!({ "id": "https://a.example/feed" }),
            not_found(),
        ),
        (
            "retry_feed",
            json!({ "id": id, "accept": true }),
            not_found(),
        ),
        (
            "retry_feed",
            json!({ "id": "../x", "accept": false }),
            not_found(),
        ),
        ("find_replacement", json!({ "id": id }), not_found()),
        ("find_replacement", json!({ "id": "../x" }), not_found()),
        (
            "replace_feed",
            json!({ "id": id, "link": "https://a.example/feed" }),
            not_found(),
        ),
        (
            "replace_feed",
            json!({ "id": id, "link": "file:///etc/passwd" }),
            not_found(),
        ),
        ("undo_replace", json!({ "id": id }), not_found()),
        ("undo_replace", json!({ "id": "../x" }), not_found()),
        ("import_feeds", json!({}), Ok(json!(null))),
        (
            "export_feeds",
            json!({ "includePrivate": false }),
            Ok(json!(null)),
        ),
        (
            "open_discussion",
            json!({ "articleId": id, "source": 0, "url": "https://a.example/" }),
            not_found(),
        ),
        (
            "allow_private_feed",
            json!({ "link": "file:///etc/passwd" }),
            Err(json!("invalid_link")),
        ),
        (
            "allow_private_feed",
            json!({ "link": "http://127.0.0.1:1/" }),
            Ok(json!(null)),
        ),
        (
            "set_feed_private",
            json!({ "id": id, "isPrivate": true }),
            not_found(),
        ),
        (
            "set_feed_full_page",
            json!({ "id": id, "fullPage": true }),
            not_found(),
        ),
        (
            "set_feed_interval",
            json!({ "id": id, "interval": "h3" }),
            not_found(),
        ),
        (
            "set_feed_interval",
            json!({ "id": id, "interval": null }),
            not_found(),
        ),
        (
            "rename_feed",
            json!({ "id": id, "name": null }),
            not_found(),
        ),
        ("folders", json!({}), Ok(json!([]))),
        (
            "create_folder",
            json!({ "parent": null, "name": " " }),
            Err(json!("not_allowed")),
        ),
        (
            "create_folder",
            json!({ "parent": id, "name": "a" }),
            not_found(),
        ),
        (
            "create_folder",
            json!({ "parent": "../x", "name": "a" }),
            not_found(),
        ),
        (
            "rename_folder",
            json!({ "id": id, "name": "a" }),
            not_found(),
        ),
        (
            "move_node",
            json!({ "id": id, "folder": id, "before": null }),
            not_found(),
        ),
        ("remove_place", json!({ "id": id }), not_found()),
        ("remove_folder", json!({ "id": id }), not_found()),
        ("restore_folder", json!({ "id": id }), not_found()),
        (
            "articles_in",
            json!({ "list": folder, "cursor": null }),
            not_found(),
        ),
        (
            "articles_in",
            json!({ "list": feed, "cursor": null }),
            not_found(),
        ),
        (
            "articles_in",
            json!({ "list": folder, "cursor": "nonsense" }),
            not_found(),
        ),
        (
            "done_all",
            json!({ "list": feed, "moment": null }),
            not_found(),
        ),
        (
            "done_all",
            json!({ "list": { "type": "feed", "id": "' OR 1" }, "moment": null }),
            not_found(),
        ),
        (
            "undo_done_all",
            json!({ "at": "2026-12-27T00:00:00Z" }),
            Ok(json!(null)),
        ),
        ("undo_done_all", json!({ "at": "nonsense" }), not_found()),
        (
            "save_position",
            json!({ "articleId": id, "seconds": 5 }),
            not_found(),
        ),
        (
            "save_position",
            json!({ "articleId": "../x", "seconds": 5 }),
            not_found(),
        ),
        (
            "note_position",
            json!({ "articleId": "../x", "seconds": 5 }),
            not_found(),
        ),
        (
            "media_problem",
            json!({ "articleId": id, "item": "episode", "hash": "00000000" }),
            Ok(json!(null)),
        ),
        (
            "media_problem",
            json!({ "articleId": id, "item": "episode", "hash": "https://a.example/" }),
            not_found(),
        ),
        // Until these do their work.
        ("set_playing", json!({ "playing": true }), Ok(json!(null))),
        // This is no installed app.
        ("launch_at_login", json!({}), Err(json!("not_allowed"))),
        (
            "set_launch_at_login",
            json!({ "on": true }),
            Err(json!("not_allowed")),
        ),
        ("close_media", json!({ "load": 0 }), Ok(json!(null))),
        (
            "close_media",
            json!({ "load": 9_007_199_254_740_991_u64 }),
            Ok(json!(null)),
        ),
        (
            "close_media",
            json!({ "load": 9_007_199_254_740_992_u64 }),
            not_found(),
        ),
        ("close_media", json!({ "load": u64::MAX }), not_found()),
    ] {
        let shown = format!("{command} {args}");
        assert_eq!(call(&window, command, args), expected, "{shown}");
    }
    for load in [json!(-1), json!(1.5), json!(1e300), json!("1"), json!(null)] {
        let result = call(&window, "close_media", json!({ "load": load }));
        let refusal = result.unwrap_err().to_string();
        assert!(refusal.contains("invalid args `load`"), "{load} {refusal}");
    }
    // The UI must not make them itself.
    for load in 1..=3 {
        assert_eq!(call(&window, "next_media_load", json!({})), Ok(json!(load)));
    }
    let catalogue = call(&window, "catalogue", json!({})).unwrap();
    for list in ["topics", "feeds", "suggestions"] {
        assert!(catalogue[list].is_array(), "{list}");
    }
    assert!(!catalogue.to_string().contains("://"));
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
        "plugin:dialog|open",
        "plugin:dialog|save",
        "plugin:dialog|message",
    ];
    for command in commands {
        let result = call(&window, command, json!({}));
        assert!(result.is_err(), "{command}: {result:?}");
    }
}

/// The page sends commands from the main thread, and the window stands still until that is free again.
#[test]
fn saving_the_settings_never_holds_up_the_window() {
    let ((_app, folder), window) = window("main");
    let settings = call(&window, "settings", json!({})).unwrap();
    // Something long is written meanwhile, as when all is marked as done.
    let other = rusqlite::Connection::open(folder.0.join("feedstone.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (send, answer) = mpsc::channel();
    let request = request("save_settings", json!({ "settings": settings }));
    let webview: &Webview<MockRuntime> = window.as_ref();
    let respond = move |_, _, response, _, _| {
        let _ = send.send(matches!(response, InvokeResponse::Ok(_)));
    };
    webview.clone().on_message(request, Box::new(respond));
    assert!(answer.try_recv().is_err(), "it goes on without an answer");
    other.execute_batch("COMMIT").unwrap();
    assert!(answer.recv_timeout(Duration::from_secs(20)).unwrap());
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
