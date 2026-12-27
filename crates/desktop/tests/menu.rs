//! The macOS menu bar, checked on the main thread: see `Cargo.toml`.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    let app = feedstone_desktop::build(feedstone_desktop::with_menu(mock_builder())).unwrap();
    assert!(app.menu().is_some(), "the app starts with a menu bar");
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    let mut settings = call(&window, "settings", json!({}));
    for language in ["es", "pt", "en"] {
        settings["language"] = json!(language);
        call(&window, "save_settings", json!({ "settings": settings }));
        assert_eq!(shown(&app), expected(language), "{language}");
    }
    println!("test the_menu_follows_the_language_setting ... ok");
}

#[cfg(target_os = "macos")]
use {
    serde_json::{Value, json},
    tauri::{
        App, WebviewWindow, WebviewWindowBuilder,
        ipc::{CallbackFn, InvokeBody},
        menu::MenuItemKind,
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
        webview::InvokeRequest,
    },
};

#[cfg(target_os = "macos")]
fn call(window: &WebviewWindow<MockRuntime>, command: &str, args: Value) -> Value {
    let request = InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "tauri://localhost".parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    let body = get_ipc_response(window, request).unwrap();
    body.deserialize().unwrap()
}

/// The texts of the menu bar, without its lines.
#[cfg(target_os = "macos")]
fn shown(app: &App<MockRuntime>) -> Vec<String> {
    let mut texts = Vec::new();
    for menu in app.menu().unwrap().items().unwrap() {
        let menu = menu.as_submenu_unchecked();
        texts.push(menu.text().unwrap());
        for item in menu.items().unwrap() {
            // A standard item brings its own shortcut and action.
            let MenuItemKind::Predefined(item) = item else {
                panic!("not a standard item");
            };
            texts.push(item.text().unwrap());
        }
    }
    texts.retain(|text| !text.is_empty());
    texts
}

/// The same texts, from the file of a language.
#[cfg(target_os = "macos")]
fn expected(language: &str) -> Vec<String> {
    let path = format!(
        "{}/../../ui/src/locales/{language}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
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
    ["feedstone".to_owned()].into_iter().chain(texts).collect()
}
