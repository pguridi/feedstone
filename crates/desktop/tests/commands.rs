//! Calls commands the way the UI does, through Tauri's own permission checks.

use serde_json::{Value, json};
use tauri::{
    WebviewWindow, WebviewWindowBuilder,
    ipc::{CallbackFn, InvokeBody},
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
    webview::InvokeRequest,
};

fn window(label: &str) -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = feedstone_desktop::build(mock_builder()).unwrap();
    let window = WebviewWindowBuilder::new(&app, label, Default::default())
        .build()
        .unwrap();
    (app, window)
}

fn call_from(
    window: &WebviewWindow<MockRuntime>,
    url: &str,
    command: &str,
    args: Value,
) -> Result<Value, Value> {
    let request = InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: url.parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(window, request).map(|body| body.deserialize().unwrap())
}

fn call(window: &WebviewWindow<MockRuntime>, command: &str, args: Value) -> Result<Value, Value> {
    let url = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };
    call_from(window, url, command, args)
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
        ("set_done", json!({ "id": "1", "done": true })),
        ("set_saved", json!({ "id": "1", "saved": true })),
        ("feeds", json!({})),
        ("remove_feed", json!({ "id": "1" })),
        ("restore_feed", json!({ "id": "1" })),
        (
            "set_feed_important",
            json!({ "id": "1", "important": true }),
        ),
        ("refresh", json!({})),
        ("save_settings", json!({ "settings": settings })),
    ];
    for (command, args) in ok {
        let result = call(&window, command, args);
        assert!(result.is_ok(), "{command}: {result:?}");
    }
    // Nothing is stored yet, so these answer with a code.
    let codes = [
        ("open_article", json!({ "id": "1" }), "not_found"),
        ("open_original", json!({ "id": "1" }), "not_found"),
        (
            "open_link",
            json!({ "articleId": "1", "link": 0 }),
            "not_found",
        ),
        (
            "add_feed",
            json!({ "link": "https://example.com/" }),
            "storage",
        ),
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
