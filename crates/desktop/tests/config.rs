//! The security settings of the shell, checked as written in its configuration files.

use std::{collections::BTreeSet, fs, path::Path};

use serde_json::{Value, json};

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' feedstone-image:; font-src 'self'; connect-src ipc: http://ipc.localhost";

/// The commands of the contract, as in `Api` in `ui/src/api/index.ts`.
const COMMANDS: [&str; 16] = [
    "home",
    "saved",
    "more_priority",
    "open_article",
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
];

fn read(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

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
        // `onArticlesChanged` listens to an event.
        .chain(["core:event:allow-listen", "core:event:allow-unlisten"].map(str::to_owned))
        .collect();
    assert_eq!(allowed, expected);
}

#[test]
fn the_app_is_described_for_macos() {
    let conf = read("tauri.conf.json");
    assert_eq!(conf["identifier"], "dev.feedstone.app");
    assert_eq!(conf["productName"], "feedstone");
    assert_eq!(conf["bundle"]["macOS"]["minimumSystemVersion"], "14.0");
    assert_eq!(conf["bundle"]["macOS"]["signingIdentity"], "-");
}

/// A window made from this file alone would be free to leave the app: see `src/window.rs`.
#[test]
fn the_window_is_made_in_rust() {
    let conf = read("tauri.conf.json");
    let windows = conf["app"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
    assert_eq!(windows[0]["create"], false);
}
