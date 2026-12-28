//! Updates from a local server, with real signatures and a real folder that is replaced.
#![cfg(target_os = "macos")]

mod common;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use common::{Folder, call, options, rss, until, wait, xml};
use feedstone_core::{fetch::Fetcher, settings::Settings, store::Store};
use feedstone_desktop::{Options, UpdateOptions};
use flate2::{Compression, write::GzEncoder};
use minisign::{KeyAlgorithm, KeyPair};
use serde_json::{Value, json};
use tauri::{
    App, Listener, Manager, WebviewWindow,
    test::{MockRuntime, mock_builder},
};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

const STABLE: &str = "dev.feedstone.app";
const DEV: &str = "dev.feedstone.app.dev";

/// An app of a channel, with a folder of its own and a server for its updates.
struct Installed {
    app: App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
    server: MockServer,
    keys: KeyPair,
    identifier: &'static str,
    bundle: PathBuf,
    told: Arc<AtomicUsize>,
    restarts: Arc<AtomicUsize>,
    mocks: AtomicU8,
    folder: Folder,
}

/// What a package claims, and what it is.
struct Offer {
    announced: &'static str,
    /// The version in the signature, if there is one.
    signed: Option<&'static str>,
    inside: &'static str,
    identifier: &'static str,
}

impl Offer {
    fn honest(identifier: &'static str, version: &'static str) -> Offer {
        Offer {
            announced: version,
            signed: Some(version),
            inside: version,
            identifier,
        }
    }

    fn package(&self) -> Vec<u8> {
        let info = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleIdentifier</key><string>{}</string>\
             <key>CFBundleShortVersionString</key><string>{}</string></dict></plist>",
            self.identifier, self.inside
        );
        let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (name, content) in [
            ("Contents/MacOS/feedstone", self.inside),
            ("Contents/Info.plist", &info),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o755);
            let name = format!("feedstone.app/{name}");
            archive
                .append_data(&mut header, name, content.as_bytes())
                .unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn signature(&self, package: &[u8], keys: &KeyPair) -> String {
        let version = self.signed.map(|version| format!("\tversion:{version}"));
        let comment = format!("timestamp:1\tfile:x{}", version.unwrap_or_default());
        let signature = minisign::sign(None, &keys.sk, package, Some(&comment), None);
        STANDARD.encode(signature.unwrap().into_string())
    }
}

fn new_keys() -> KeyPair {
    KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap()
}

impl Installed {
    /// Without checks by itself, so that a test decides when one runs.
    fn new(identifier: &'static str, version: &str) -> Installed {
        let folder = Folder::new();
        let store = Store::open(&database(&folder.0)).unwrap();
        let settings = Settings {
            check_updates: false,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        Self::start(identifier, version, folder, |_, _| {})
    }

    fn start(
        identifier: &'static str,
        version: &str,
        folder: Folder,
        prepare: impl FnOnce(&MockServer, &KeyPair),
    ) -> Installed {
        let server = wait(MockServer::start());
        let keys = new_keys();
        prepare(&server, &keys);
        let bundle = folder.0.join("feedstone.app");
        let program = bundle.join("Contents/MacOS/feedstone");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, version).unwrap();

        let mut context = feedstone_desktop::context();
        context.package_info_mut().version = version.parse().unwrap();
        let config = context.config_mut();
        config.identifier = identifier.into();
        let key = keys.pk.to_box().unwrap().into_string();
        let feed = format!("{}/latest.json", server.uri());
        let updater = json!({ "pubkey": STANDARD.encode(key), "endpoints": [feed] });
        config.plugins.0.insert("updater".into(), updater);

        let restarts = Arc::new(AtomicUsize::new(0));
        let count = restarts.clone();
        let local = || HashSet::from([("127.0.0.1".into(), server.address().port())]);
        let options = Options {
            fetcher: Fetcher::new(local()),
            updates: UpdateOptions {
                program: Some(program),
                restart: Some(Arc::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                })),
                ..UpdateOptions::new(Fetcher::new(local()))
            },
            ..options(&folder.0)
        };
        let mut app = feedstone_desktop::build_as(mock_builder(), options, context).unwrap();
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        app.listen("update-changed", move |event| {
            assert_eq!(event.payload(), "null", "the event says nothing");
            count.fetch_add(1, Ordering::SeqCst);
        });
        // As when the real app starts: it opens the window and looks for updates.
        run_once(&mut app);
        let window = app.get_webview_window("main").unwrap();
        Installed {
            app,
            window,
            server,
            keys,
            identifier,
            bundle,
            told,
            restarts,
            mocks: AtomicU8::new(0),
            folder,
        }
    }

    /// Announces a version with this signature, and serves the package.
    fn publish(&self, version: &str, package: Vec<u8>, signature: &str) {
        let url = format!("{}/package", self.server.uri());
        self.announce(version, &url, signature);
        self.serve(
            "/package",
            ResponseTemplate::new(200).set_body_bytes(package),
        );
    }

    fn announce(&self, version: &str, url: &str, signature: &str) {
        self.serve("/latest.json", feed(version, url, signature));
    }

    /// Answers at this path, instead of what was there before.
    fn serve(&self, at: &str, response: ResponseTemplate) {
        let priority = u8::MAX - 1 - self.mocks.fetch_add(1, Ordering::SeqCst);
        mount(&self.server, at, response, priority);
    }

    fn offer(&self, offer: &Offer) {
        let package = offer.package();
        let signature = offer.signature(&package, &self.keys);
        self.publish(offer.announced, package, &signature);
    }

    fn check(&self) -> Result<Value, Value> {
        call(&self.window, "check_for_updates", json!({}))
    }

    /// The version that a restart brings.
    fn ready(&self) -> Value {
        call(&self.window, "update_info", json!({})).unwrap()["ready"].clone()
    }

    fn hits(&self, at: &str) -> usize {
        let requests = wait(self.server.received_requests()).unwrap();
        requests.iter().filter(|r| r.url.path() == at).count()
    }

    /// The version of the app on the disk.
    fn on_disk(&self) -> String {
        fs::read_to_string(self.bundle.join("Contents/MacOS/feedstone")).unwrap()
    }

    /// Asks for the restart, and gives the answer, which only comes when it fails.
    fn restart(&self) -> thread::JoinHandle<Result<Value, Value>> {
        let window = self.window.clone();
        thread::spawn(move || call(&window, "restart_to_update", json!({})))
    }

    /// Lets the main thread work until this is so.
    fn run_until(&mut self, what: &str, done: impl Fn(&Installed) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
            run_once(&mut self.app);
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Lets the main thread do what waits for it.
#[allow(deprecated)]
fn run_once(app: &mut App<MockRuntime>) {
    app.run_iteration(|_, _| {});
}

/// The lowest priority wins.
fn mount(server: &MockServer, at: &str, response: ResponseTemplate, priority: u8) {
    let mock = Mock::given(path(at)).respond_with(response);
    wait(mock.with_priority(priority).mount(server));
}

fn feed(version: &str, url: &str, signature: &str) -> ResponseTemplate {
    let package = json!({ "url": url, "signature": signature });
    ResponseTemplate::new(200).set_body_json(json!({
        "version": version,
        "platforms": { "darwin-aarch64": package, "darwin-x86_64": package },
    }))
}

#[test]
fn at_the_start_a_newer_version_is_downloaded_and_waits() {
    for (identifier, old, new) in [
        (STABLE, "0.9.0", "0.10.0"),
        (DEV, "0.2.0-dev.9", "0.2.0-dev.10"),
    ] {
        let app = Installed::start(identifier, old, Folder::new(), |server, keys| {
            let offer = Offer::honest(identifier, new);
            let package = offer.package();
            let url = format!("{}/package", server.uri());
            let feed = feed(new, &url, &offer.signature(&package, keys));
            mount(server, "/latest.json", feed, u8::MAX);
            let answer = ResponseTemplate::new(200).set_body_bytes(package);
            mount(server, "/package", answer, u8::MAX);
        });
        until("an update is ready", || app.ready() == new);
        until("the UI hears of it", || {
            app.told.load(Ordering::SeqCst) == 1
        });
        assert_eq!(app.on_disk(), old, "nothing is installed yet");
        assert_eq!(app.restarts.load(Ordering::SeqCst), 0);

        // Looking again does not download it again.
        let info = app.check().unwrap();
        let channel = if identifier == DEV { "dev" } else { "stable" };
        let expected = json!({ "version": old, "channel": channel, "ready": new });
        assert_eq!(info, expected);
        assert_eq!(app.hits("/package"), 1);
        assert_eq!(app.told.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn with_the_setting_off_only_the_user_starts_a_check() {
    let app = Installed::new(STABLE, "1.0.0");
    app.offer(&Offer::honest(STABLE, "1.1.0"));
    thread::sleep(Duration::from_millis(500));
    assert_eq!(app.hits("/latest.json"), 0);
    assert_eq!(app.check().unwrap()["ready"], "1.1.0");
}

#[test]
fn an_update_that_is_not_genuine_is_refused() {
    let app = Installed::new(STABLE, "1.0.0");
    let honest = || Offer::honest(STABLE, "1.1.0");
    let refused = |what: &str| {
        assert_eq!(app.check(), Err(json!("refused")), "{what}");
        assert_eq!(app.ready(), Value::Null, "{what}");
        assert_eq!(app.told.load(Ordering::SeqCst), 0, "{what}");
    };

    let package = honest().package();
    let signature = honest().signature(&package, &app.keys);
    for at in [0, package.len() / 2, package.len() - 1] {
        let mut changed = package.clone();
        changed[at] ^= 1;
        app.publish("1.1.0", changed, &signature);
        refused("a changed byte");
    }
    let mut longer = package.clone();
    longer.push(0);
    app.publish("1.1.0", longer, &signature);
    refused("an extra byte");

    let other = honest().signature(&package, &new_keys());
    app.publish("1.1.0", package.clone(), &other);
    refused("another key");
    for missing in ["", "bm90IGEgc2lnbmF0dXJl"] {
        app.publish("1.1.0", package.clone(), missing);
        refused("no signature");
    }

    for (what, offer) in [
        (
            "an old version announced as a new one",
            Offer {
                announced: "1.1.0",
                ..Offer::honest(STABLE, "0.9.0")
            },
        ),
        (
            "a signature without a version",
            Offer {
                signed: None,
                ..honest()
            },
        ),
        (
            "another version inside",
            Offer {
                inside: "0.9.0",
                ..honest()
            },
        ),
        ("the other channel", Offer::honest(DEV, "1.1.0")),
        (
            "the other channel, with a version of its own",
            Offer::honest(DEV, "1.1.0-dev.7"),
        ),
    ] {
        app.offer(&offer);
        refused(what);
    }

    // The same app, to show that the checks above failed for the right reason.
    app.offer(&honest());
    assert_eq!(app.check().unwrap()["ready"], "1.1.0");
}

#[test]
fn a_dev_app_refuses_the_package_of_stable() {
    let app = Installed::new(DEV, "0.2.0-dev.9");
    app.offer(&Offer::honest(STABLE, "0.2.0"));
    assert_eq!(app.check(), Err(json!("refused")));
    assert_eq!(app.ready(), Value::Null);
}

#[test]
fn the_same_or_an_older_version_is_not_even_downloaded() {
    for (identifier, current, offered) in [
        (STABLE, "1.0.0", "1.0.0"),
        (STABLE, "1.0.0", "0.9.9"),
        (STABLE, "1.0.0", "1.0.0-dev.99"),
        (DEV, "0.2.0-dev.10", "0.2.0-dev.10"),
        (DEV, "0.2.0-dev.10", "0.2.0-dev.9"),
    ] {
        let app = Installed::new(identifier, current);
        app.offer(&Offer::honest(identifier, offered));
        assert_eq!(app.check().unwrap()["ready"], Value::Null, "{offered}");
        assert_eq!(app.hits("/package"), 0, "{offered}");
    }
}

#[test]
fn a_package_from_elsewhere_or_without_https_is_refused() {
    let app = Installed::new(STABLE, "1.0.0");
    let offer = Offer::honest(STABLE, "1.1.0");
    let package = offer.package();
    let signature = offer.signature(&package, &app.keys);
    let refused = |what: &str| assert_eq!(app.check(), Err(json!("refused")), "{what}");

    app.announce("1.1.0", "https://evil.example/p", &signature);
    refused("another site");
    app.announce("1.1.0", "file:///etc/passwd", &signature);
    refused("a file");

    app.publish("1.1.0", package, &signature);
    let to_http = ResponseTemplate::new(302).insert_header("location", "http://1.1.1.1/");
    app.serve("/package", to_http.clone());
    refused("a redirect to http");
    app.serve("/latest.json", to_http);
    refused("a feed that leads to http");
}

#[test]
fn a_feed_that_makes_no_sense_changes_nothing() {
    let app = Installed::new(STABLE, "1.0.0");
    let ok = |body: &str| ResponseTemplate::new(200).set_body_string(body);
    let version = r#"{ "version": "1.1.0", "platforms": {} }"#;
    for (answer, code) in [
        // As before the first release.
        (ResponseTemplate::new(404), "unavailable"),
        (ResponseTemplate::new(204), "unavailable"),
        (ok(""), "unavailable"),
        (ok("<html>"), "unavailable"),
        (ok(&"[".repeat(60_000)), "unavailable"),
        (ok(r#"{ "version": "newest" }"#), "unavailable"),
        (ok(version), "unavailable"),
        (ok(&"x".repeat(100_000)), "refused"),
    ] {
        app.serve("/latest.json", answer);
        assert_eq!(app.check(), Err(json!(code)));
        assert_eq!(app.ready(), Value::Null);
    }
}

#[test]
fn an_update_that_is_no_longer_offered_is_dropped() {
    let app = Installed::new(STABLE, "1.0.0");
    app.offer(&Offer::honest(STABLE, "1.2.0"));
    assert_eq!(app.check().unwrap()["ready"], "1.2.0");
    // It was bad, so the feed is back at the one before.
    app.offer(&Offer::honest(STABLE, "1.1.0"));
    assert_eq!(app.check().unwrap()["ready"], "1.1.0");
    app.offer(&Offer::honest(STABLE, "1.0.0"));
    assert_eq!(app.check().unwrap()["ready"], Value::Null);
    assert_eq!(app.restart().join().unwrap(), Err(json!("unavailable")));

    // A failure says nothing about the one that is ready.
    app.offer(&Offer::honest(STABLE, "1.2.0"));
    app.check().unwrap();
    app.serve("/latest.json", ResponseTemplate::new(500));
    assert_eq!(app.check(), Err(json!("unavailable")));
    assert_eq!(app.ready(), "1.2.0");
}

#[test]
fn a_restart_installs_it_after_the_refresh_and_before_any_write() {
    let mut app = Installed::new(STABLE, "1.0.0");
    let feed = format!("{}/feed", app.server.uri());
    app.serve("/feed", xml(&rss("Pier", "")));
    call(&app.window, "add_feed", json!({ "link": feed })).unwrap();
    app.offer(&Offer::honest(STABLE, "1.1.0"));
    app.check().unwrap();

    let slow = xml(&rss("Pier", "")).set_delay(Duration::from_secs(2));
    app.serve("/feed", slow);
    let before = app.hits("/feed");
    let window = app.window.clone();
    let refresh = thread::spawn(move || call(&window, "refresh", json!({})));
    until("the refresh runs", || app.hits("/feed") > before);

    let _no_answer = app.restart();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(app.on_disk(), "1.0.0", "installed during a refresh");
    assert!(!refresh.is_finished());

    app.run_until("it restarts", |app| {
        app.restarts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(refresh.join().unwrap(), Ok(Value::Null));
    assert_eq!(app.on_disk(), "1.1.0");
    let store = Store::open(&database(&app.folder.0)).unwrap();
    assert_eq!(store.feeds().unwrap().len(), 1, "the data is still there");
}

#[test]
fn an_app_that_cannot_be_replaced_stays_and_says_so() {
    let app = Installed::new(STABLE, "1.0.0");
    app.offer(&Offer::honest(STABLE, "1.1.0"));
    app.check().unwrap();
    fs::remove_dir_all(&app.bundle).unwrap();
    assert_eq!(app.restart().join().unwrap(), Err(json!("not_installed")));
    assert_eq!(app.restarts.load(Ordering::SeqCst), 0);
    assert_eq!(app.ready(), "1.1.0", "it can be tried again");
}

#[test]
fn a_local_build_never_asks() {
    let app = Installed::start("dev.feedstone.app.local", "0.0.1", Folder::new(), |_, _| {});
    app.offer(&Offer::honest(app.identifier, "1.1.0"));
    thread::sleep(Duration::from_millis(500));
    assert_eq!(app.check(), Err(json!("unavailable")));
    assert_eq!(app.hits("/latest.json"), 0);
}

#[test]
fn the_ui_cannot_call_the_updater_itself() {
    let app = Installed::new(STABLE, "1.0.0");
    for command in ["check", "download", "install", "download_and_install"] {
        let command = format!("plugin:updater|{command}");
        let answer = call(&app.window, &command, json!({}));
        let Err(Value::String(answer)) = answer else {
            panic!("{command}: {answer:?}");
        };
        assert!(answer.contains("not allowed"), "{answer}");
    }
}

/// As after going back to an older app by hand. The way out is an update.
#[test]
fn an_app_that_is_too_old_for_its_data_says_so_and_can_still_update() {
    let folder = Folder::new();
    drop(Store::open(&database(&folder.0)).unwrap());
    let sql = rusqlite::Connection::open(database(&folder.0)).unwrap();
    sql.pragma_update(None, "user_version", 10_000).unwrap();
    drop(sql);

    let mut app = Installed::start(STABLE, "1.0.0", folder, |_, _| {});
    for command in ["settings", "feeds"] {
        let answer = call(&app.window, command, json!({}));
        assert_eq!(answer, Err(json!("too_new")), "{command}");
    }
    app.offer(&Offer::honest(STABLE, "1.1.0"));
    assert_eq!(app.check().unwrap()["ready"], "1.1.0");
    let _no_answer = app.restart();
    app.run_until("it restarts", |app| {
        app.restarts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(app.on_disk(), "1.1.0");
    let version = rusqlite::Connection::open(database(&app.folder.0))
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0));
    assert_eq!(version.unwrap(), 10_000, "the data was not touched");
}

fn database(folder: &Path) -> PathBuf {
    folder.join("feedstone.db")
}
