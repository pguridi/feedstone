//! The security settings of the shell, checked as written in its configuration files.

use std::{collections::BTreeSet, fs, path::Path};

use crate::common::{read, read_text};
use serde_json::{Value, json};
use tauri::test::MockRuntime;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' feedstone-image:; \
    media-src feedstone-media:; font-src 'self'; connect-src ipc: http://ipc.localhost";

/// The commands of the contract, as in `Api` in `ui/src/api/index.ts`.
pub const COMMANDS: [&str; 82] = [
    "home",
    "saved",
    "more_priority",
    "open_article",
    "article_versions",
    "open_version",
    "compare_versions",
    "show_newest",
    "set_done",
    "set_saved",
    "open_original",
    "open_link",
    "feeds",
    "add_feed",
    "remove_feed",
    "restore_feed",
    "set_feed_important",
    "refresh",
    "settings",
    "save_settings",
    "update_info",
    "check_for_updates",
    "restart_to_update",
    "search",
    "find_podcasts",
    "import_feeds",
    "export_feeds",
    "open_discussion",
    "allow_private_feed",
    "set_feed_private",
    "set_feed_full_page",
    "set_feed_interval",
    "folders",
    "create_folder",
    "rename_folder",
    "move_node",
    "remove_place",
    "remove_folder",
    "restore_folder",
    "articles_in",
    "done_all",
    "undo_done_all",
    "rename_feed",
    "unread",
    "save_position",
    "note_position",
    "media_problem",
    "set_playing",
    "launch_at_login",
    "set_launch_at_login",
    "close_media",
    "next_media_load",
    "catalogue",
    "follow_catalogue",
    "look_at_catalogue",
    "retry_feed",
    "find_replacement",
    "replace_feed",
    "undo_replace",
    "pictures",
    "topics",
    "set_topics",
    "set_feed_topic",
    "pictures_in_view",
    "sync_status",
    "connect_server",
    "disconnect_server",
    "compare_server",
    "choose_first_sync",
    "server_feeds",
    "answer_gone_feeds",
    "answer_new_feeds",
    "ai_status",
    "connect_ai",
    "disconnect_ai",
    "ai_models",
    "test_ai",
    "retry_ai",
    "choose_ai_model",
    "set_ai_automatic",
    "set_ai_limit",
    "set_feed_ai",
];

#[test]
fn csp_is_the_agreed_one() {
    let security = &read("tauri.conf.json")["app"]["security"];
    assert_eq!(security["csp"], CSP);
    // Tauri would add a nonce to style-src, and browsers then ignore 'unsafe-inline'.
    // Scripts must keep Tauri's protection.
    assert_eq!(
        security["dangerousDisableAssetCspModification"],
        json!(["style-src"])
    );
}

#[test]
fn development_csp_only_adds_the_vite_address() {
    let conf = read("tauri.conf.json");
    let dev_url = conf["build"]["devUrl"].as_str().unwrap();
    assert_eq!(dev_url, "http://127.0.0.1:5173");
    let socket = dev_url.replace("http:", "ws:");
    let expected = CSP.replace("connect-src", &format!("connect-src {dev_url} {socket}"));
    assert_eq!(conf["app"]["security"]["devCsp"], expected);
}

/// WebView2 gets our schemes as http. Everywhere else that name would be a server on this computer.
#[test]
fn only_windows_has_media_over_http() {
    let of_windows = |csp: &Value| {
        let own = "media-src feedstone-media:";
        let csp = csp.as_str().unwrap();
        assert_eq!(csp.matches(own).count(), 1);
        csp.replace(own, &format!("{own} http://feedstone-media.localhost"))
    };
    let security = &read("tauri.conf.json")["app"]["security"];
    let csp = of_windows(&security["csp"]);
    let mut windows = read("tauri.windows.conf.json");
    windows.as_object_mut().unwrap().remove("$schema");
    let dev = of_windows(&security["devCsp"]);
    let expected = json!({ "app": { "security": { "csp": csp, "devCsp": dev } } });
    assert_eq!(windows, expected, "and nothing else");

    let files = fs::read_dir(env!("CARGO_MANIFEST_DIR")).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|name| name.contains(".conf.")).collect();
    names.sort();
    assert_eq!(names, ["tauri.conf.json", "tauri.windows.conf.json"]);

    // What this app was built with.
    let context = feedstone_desktop::context::<MockRuntime>();
    let built = context.config().app.security.csp.as_ref().unwrap();
    let expected = if cfg!(windows) { &csp } else { CSP };
    assert_eq!(built.to_string(), expected);
}

#[test]
fn tauri_is_not_a_global_and_the_frontend_is_bundled() {
    let conf = read("tauri.conf.json");
    assert_eq!(conf["app"]["withGlobalTauri"], false);
    assert_eq!(conf["build"]["frontendDist"], "../../ui/dist");
}

#[test]
fn only_the_main_window_may_use_only_the_contract() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, ["main.json"]);

    let main = read("capabilities/main.json");
    assert_eq!(main["windows"], json!(["main"]));
    for wider in ["webviews", "remote"] {
        assert!(main.get(wider).is_none(), "{wider} widens the access");
    }

    let allowed: BTreeSet<_> = main["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|permission| permission.as_str().unwrap().to_owned())
        .collect();
    let expected: BTreeSet<_> = COMMANDS
        .iter()
        .map(|command| format!("allow-{}", command.replace('_', "-")))
        // `onArticlesChanged` and `onUpdates` listen to events.
        .chain(["core:event:allow-listen", "core:event:allow-unlisten"].map(str::to_owned))
        .collect();
    assert_eq!(allowed, expected);
}

#[test]
fn the_app_is_described_for_macos() {
    let conf = read("tauri.conf.json");
    assert_eq!(conf["bundle"]["macOS"]["minimumSystemVersion"], "14.0");
    assert_eq!(conf["bundle"]["macOS"]["signingIdentity"], "-");
}

/// What no test can see from outside, because it is only there in the finished app.
#[test]
fn the_finished_app_uses_its_protections() {
    let source = |file: &str| {
        let text = read_text(&format!("src/{file}"));
        let code = text.lines().filter(|line| !line.trim().starts_with("//"));
        code.collect::<Vec<_>>().join("\n")
    };
    assert!(source("window.rs").contains("window.proxy_url(\"http://127.0.0.1:1\""));
    // Tauri lets nobody else make this event, so no test can send it.
    let lib = source("lib.rs");
    let reopen = lib.split("RunEvent::Reopen { .. }").nth(1).unwrap();
    assert!(reopen.trim_start().starts_with("=> window::reopened(app),"));
    assert!(lib.contains("const PATIENCE: Duration = Duration::from_secs(10);"));
    let run = lib.split("pub fn run() {").nth(1).unwrap();
    let run = run.split("\n}").next().unwrap();
    assert!(run.contains("hide_panic_messages();"));
    assert!(run.contains("real_options(context.config())"));
    assert!(run.contains("run_one_copy(app, PATIENCE,"));
    assert!(run.contains("tray::start(app, Language::Auto)"));
    // Without an icon in the menu bar, the one in the Dock comes back.
    assert!(run.contains("app.set_activation_policy(ActivationPolicy::Regular)"));
    // No test starts with `--hidden`, so none would see a window at each login.
    assert!(lib.contains("is_hidden: login::is_hidden(env::args_os()),"));
    assert!(lib.contains("builder.activate_ignoring_other_apps(false)"));
    assert!(lib.contains("app.set_activation_policy(ActivationPolicy::Accessory)"));
    assert!(source("main.rs").contains("feedstone_desktop::run()"));
    // Tauri's own restart would pass on `--hidden`, and end this test.
    let updates = source("updates.rs");
    assert!(updates.contains("None => restart_app(&handle),"));
    assert!(updates.contains("login::to_be_seen(env.args_os)"));
    assert!(!updates.contains("handle.restart()"));
}

/// A window made from this file alone would be free to leave the app: see `src/window.rs`.
#[test]
fn the_window_is_made_in_rust() {
    let conf = read("tauri.conf.json");
    let windows = conf["app"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
    assert_eq!(windows[0]["create"], false);
    // Any script in the page could hear the paths of files dropped on the window.
    assert_eq!(windows[0]["dragDropEnabled"], false);
}

/// The identifier also names the data folder. Changing one that is published loses the data and the
/// updates of everyone who has that app.
#[test]
fn stable_dev_and_local_are_three_apps() {
    let names = |file: &str| {
        let conf = read(file);
        ["identifier", "productName"].map(|key| conf[key].as_str().unwrap().to_owned())
    };
    assert_eq!(
        names("channels/stable.json"),
        ["dev.feedstone.app", "feedstone"]
    );
    assert_eq!(
        names("channels/dev.json"),
        ["dev.feedstone.app.dev", "feedstone Dev"]
    );
    assert_eq!(
        names("tauri.conf.json"),
        ["dev.feedstone.app.local", "feedstone Local"]
    );
    let icon = |file: &str| fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
    let dev = read("channels/dev.json");
    let icons = dev["bundle"]["icon"].as_array().unwrap();
    assert_eq!(icons.len(), 5);
    for file in icons.iter().map(|file| file.as_str().unwrap()) {
        assert_ne!(icon(file), icon(&file.replace("icons/dev/", "icons/")));
    }
}

/// A channel changes who the app is and where its updates come from, and no other setting.
#[test]
fn each_channel_has_its_own_feed_over_https() {
    let releases = "https://github.com/pguridi/feedstone/releases";
    let feed = |name: &str| {
        let conf = read(&format!("channels/{name}.json"));
        let mut keys: Vec<_> = conf.as_object().unwrap().keys().cloned().collect();
        keys.retain(|key| key != "$schema" && key != "bundle");
        keys.sort();
        assert_eq!(keys, ["identifier", "plugins", "productName"], "{name}");
        // Nothing here may allow http.
        let updater = conf["plugins"]["updater"].as_object().unwrap();
        let mut keys: Vec<_> = updater.keys().collect();
        keys.sort();
        assert_eq!(keys, ["endpoints", "pubkey"], "{name}");
        updater["endpoints"].clone()
    };
    assert_eq!(
        feed("stable"),
        json!([format!("{releases}/latest/download/latest.json")])
    );
    assert_eq!(
        feed("dev"),
        json!([format!("{releases}/download/dev-feed/latest.json")])
    );
    assert_eq!(
        read("channels/dev.json")["bundle"]
            .as_object()
            .unwrap()
            .len(),
        1
    );

    let updater = read("tauri.conf.json")["plugins"]["updater"].clone();
    // A local build has neither.
    assert_eq!(updater, json!({ "pubkey": "", "endpoints": [] }));
}

/// With the same key, a push to `develop` could make an update for the stable apps.
#[test]
fn each_channel_has_its_own_key() {
    let [stable, dev] = ["stable", "dev"].map(|name| {
        let key = read(&format!("channels/{name}.json"))["plugins"]["updater"]["pubkey"].clone();
        key.as_str().unwrap().to_owned()
    });
    // Both are empty until the owner makes them.
    assert!(stable.is_empty() || stable != dev);
}
