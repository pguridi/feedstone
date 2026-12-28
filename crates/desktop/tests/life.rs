//! The app while its window is closed, and one copy of it at a time.

mod common;

use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};

use common::{Folder, Killed, Setup, call, context_without_icon, item, options, rss, until, xml};
use feedstone_core::store::Store;
use feedstone_desktop::{Dialogs, Options, Question, hide, is_shown, on_event, show, take_lock};
use serde_json::{Value, json};
use tauri::{
    App, AppHandle, Manager, WebviewWindow,
    test::{MockRuntime, mock_builder},
};

/// Far more than anything here needs.
const LONG: Duration = Duration::from_secs(20);

fn build(options: Options) -> App<MockRuntime> {
    feedstone_desktop::build_as(mock_builder(), options, context_without_icon()).unwrap()
}

/// An app that runs, on a thread that stands for the main one. It does one thing a second.
struct Running {
    app: AppHandle<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
    ended: Receiver<()>,
}

impl Running {
    fn start(options: Options) -> Running {
        let (send, started) = mpsc::channel();
        let (end, ended) = mpsc::channel();
        thread::spawn(move || {
            let app = build(options);
            send.send(app.handle().clone()).unwrap();
            app.run(on_event);
            let _ = end.send(());
        });
        let app = started.recv_timeout(LONG).unwrap();
        until("the window opens", || {
            app.get_webview_window("main").is_some()
        });
        let window = app.get_webview_window("main").unwrap();
        Running { app, window, ended }
    }

    /// Closes the window, and waits until the app has dealt with that.
    fn close(&self) {
        self.window.close().unwrap();
        let (send, done) = mpsc::channel();
        let look = move || {
            let _ = send.send(());
        };
        // An error is that the app has ended.
        let _ = self.app.run_on_main_thread(look);
        let _ = done.recv_timeout(LONG);
    }

    fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, command, args)
    }
}

#[test]
fn closing_hides_the_window_and_the_page_goes_on() {
    let folder = Folder::new();
    let running = Running::start(options(&folder.0));
    assert!(is_shown(&running.app));
    running.close();
    assert!(!is_shown(&running.app));
    assert!(running.app.get_webview_window("main").is_some());
    assert!(running.call("settings", json!({})).is_ok());

    show(&running.app).unwrap();
    assert!(is_shown(&running.app));
    assert_eq!(running.app.webview_windows().len(), 1, "the same window");
    assert!(running.ended.try_recv().is_err());
}

#[test]
fn without_keep_running_closing_ends_the_app() {
    let folder = Folder::new();
    let running = Running::start(options(&folder.0));
    let mut settings = running.call("settings", json!({})).unwrap();
    settings["keep_running"] = json!(false);
    let args = json!({ "settings": settings });
    running.call("save_settings", args).unwrap();
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
}

/// Closed before the settings are known, it ends as soon as they are.
#[test]
fn without_keep_running_the_next_start_also_ends_with_its_window() {
    let folder = Folder::new();
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    let mut settings = store.settings().unwrap();
    settings.keep_running = false;
    store.save_settings(&settings).unwrap();
    drop(store);
    let running = Running::start(options(&folder.0));
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
}

/// Home picks its articles when it is loaded, and the UI loads it when it hears of a change.
#[test]
fn articles_that_arrive_while_hidden_take_no_places_in_priority() {
    let feed = |count: usize| {
        let items = (0..count).map(|n| item(&format!("Article {n}"), "", "Text"));
        rss("Pier", &items.collect::<String>())
    };
    let setup = Setup::new();
    setup.add("/feed", &feed(1));
    let app = setup.app.handle();
    hide(app);
    let before = setup.changes();
    setup.serve("/feed", xml(&feed(3)));
    setup.call("refresh", json!({})).unwrap();
    assert_eq!(setup.store().latest(10).unwrap().len(), 3, "they arrived");
    assert_eq!(setup.changes(), before, "the UI hears nothing");
    show(app).unwrap();
    assert!(setup.changes() > before, "now it does");
}

/// A dialog that stays until the test closes it, and notes whether the window was there.
#[derive(Default)]
struct Slow {
    app: OnceLock<AppHandle<MockRuntime>>,
    shown: Mutex<Vec<bool>>,
    close: Mutex<Option<Receiver<()>>>,
}

impl Slow {
    fn wait(&self) {
        let app = self.app.get().expect("the app runs");
        self.shown.lock().unwrap().push(is_shown(app));
        if let Some(close) = self.close.lock().unwrap().take() {
            let _ = close.recv_timeout(LONG);
        }
    }
}

impl Dialogs for Slow {
    fn pick_opml(&self) -> Option<PathBuf> {
        self.wait();
        None
    }

    fn save_opml(&self) -> Option<PathBuf> {
        self.wait();
        None
    }

    fn confirm(&self, _: Question) -> bool {
        self.wait();
        false
    }
}

fn with_slow_dialogs(folder: &Folder) -> (Running, Arc<Slow>) {
    let slow = Arc::new(Slow::default());
    let running = Running::start(Options {
        dialogs: Some(slow.clone()),
        ..options(&folder.0)
    });
    slow.app.set(running.app.clone()).unwrap();
    (running, slow)
}

/// It would go away together with the window, and with it the way to answer.
#[test]
fn a_window_with_a_dialog_stays() {
    let folder = Folder::new();
    let (running, slow) = with_slow_dialogs(&folder);
    let (close, closed) = mpsc::channel();
    *slow.close.lock().unwrap() = Some(closed);
    let window = running.window.clone();
    let asking = thread::spawn(move || call(&window, "import_feeds", json!({})));
    until("the dialog opens", || {
        !slow.shown.lock().unwrap().is_empty()
    });
    running.close();
    assert!(is_shown(&running.app));
    close.send(()).unwrap();
    assert_eq!(asking.join().unwrap(), Ok(json!(null)));
    running.close();
    assert!(!is_shown(&running.app));
}

/// The user asked for it, and closed the window before it came.
#[test]
fn a_dialog_brings_the_window_back() {
    let folder = Folder::new();
    let (running, slow) = with_slow_dialogs(&folder);
    running.close();
    assert!(!is_shown(&running.app));
    let args = json!({ "includePrivate": false });
    for (command, args) in [("import_feeds", json!({})), ("export_feeds", args)] {
        hide(&running.app);
        assert_eq!(running.call(command, args), Ok(json!(null)));
    }
    assert_eq!(*slow.shown.lock().unwrap(), [true, true]);
}

#[test]
fn a_second_copy_does_not_open_the_store() {
    let folder = Folder::new();
    let first = take_lock(&folder.0, Duration::ZERO).unwrap();
    assert!(first.is_some());
    let app = build(options(&folder.0));
    let handle = app.handle().clone();
    let (end, ended) = mpsc::channel();
    // Without the lock it would run for good, and that ends with the tests.
    thread::spawn(move || {
        feedstone_desktop::run_one_copy(app, Duration::ZERO, on_event);
        end.send(()).unwrap();
    });
    ended.recv_timeout(LONG).expect("the second copy ends");
    assert!(handle.get_webview_window("main").is_none());
    assert!(!folder.0.join("feedstone.db").exists());
}

/// After an update the new app starts while the old one still ends.
#[test]
fn the_lock_waits_for_an_app_that_ends() {
    let folder = Folder::new();
    let old = take_lock(&folder.0, Duration::ZERO).unwrap().unwrap();
    assert!(take_lock(&folder.0, Duration::ZERO).unwrap().is_none());
    let ends = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        drop(old);
    });
    assert!(take_lock(&folder.0, LONG).unwrap().is_some());
    ends.join().unwrap();
}

const FOLDER: &str = "FEEDSTONE_LOCK_TEST";

/// Not a test on its own: the process that the next test kills.
#[test]
fn holds_the_lock_until_it_is_killed() {
    let Some(folder) = env::var_os(FOLDER) else {
        return;
    };
    let folder = PathBuf::from(folder);
    let _lock = take_lock(&folder, LONG).unwrap().expect("it is free");
    fs::write(folder.join("held"), "").unwrap();
    // It ends by itself when the other test does not kill it.
    thread::sleep(3 * LONG);
}

#[test]
fn the_lock_is_free_after_a_crash() {
    let folder = Folder::new();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "holds_the_lock_until_it_is_killed"])
        .env(FOLDER, &folder.0)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let child = Killed(child);
    until("the other process has it", || {
        folder.0.join("held").exists()
    });
    assert!(take_lock(&folder.0, Duration::ZERO).unwrap().is_none());
    drop(child);
    assert!(take_lock(&folder.0, LONG).unwrap().is_some());
}
