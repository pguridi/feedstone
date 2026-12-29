//! The app while its window is closed, and one copy of it at a time.

use std::{
    collections::HashSet,
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

use crate::common::{
    Folder, Killed, LONG, Running, Setup, call, item, options, rss, run, titles, until,
    window_opens, xml,
};
use feedstone_core::{fetch::Fetcher, store::Store};
use feedstone_desktop::{
    Dialogs, Options, Question, hide, icon_chosen, icon_is_there, is_shown, on_event, run_one_copy,
    show, start, take_lock,
};
use serde_json::json;
use tauri::{AppHandle, Manager, RunEvent, menu::MenuEvent, test::MockRuntime};
use uuid::Uuid;

/// A feed of articles.
fn pier(count: usize) -> String {
    let items = (0..count).map(|n| item(&format!("Article {n}"), "", "Text"));
    rss("Pier", &items.collect::<String>())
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
    running.turn_off_keep_running();
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
}

/// Nobody would find the app again.
#[test]
fn without_an_icon_closing_ends_the_app() {
    let folder = Folder::new();
    let running = Running::start_without_icon(options(&folder.0));
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
}

#[test]
fn a_script_cannot_end_the_app() {
    let folder = Folder::new();
    let running = Running::start(options(&folder.0));
    running.close();
    running.turn_off_keep_running();
    // A window that is destroyed is gone after the next thing that the main thread does.
    running.wait();
    assert!(running.app.get_webview_window("main").is_some());
    assert!(running.ended.try_recv().is_err());
}

/// The next start reads the setting.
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

/// An app that runs, with an article to hear, and the store to look at it.
fn listening() -> (Setup, Running, Uuid) {
    let setup = Setup::new();
    setup.add("/feed", &pier(1));
    let article = setup.article("Article 0").parse().unwrap();
    let running = Running::start(options(&setup.folder.0));
    (setup, running, article)
}

impl Running {
    fn hears(&self, command: &str, article: Uuid, seconds: f64) {
        let args = json!({ "articleId": article, "seconds": seconds });
        assert_eq!(self.call(command, args), Ok(json!(null)));
    }
}

#[test]
fn the_place_in_an_episode_is_written_when_the_app_ends() {
    let (setup, running, article) = listening();
    running.hears("save_position", article, 750.0);
    running.hears("note_position", article, 758.9);
    let store = setup.store();
    assert_eq!(store.position(article).unwrap(), 750, "only in memory");
    running.turn_off_keep_running();
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
    assert_eq!(store.position(article).unwrap(), 758);
}

/// Cmd+Q and the end of the session: the system ends the app, and Tauri says only this.
#[test]
fn the_place_in_an_episode_is_written_when_the_system_ends_the_app() {
    let (setup, running, article) = listening();
    running.hears("note_position", article, 758.0);
    on_event(&running.app, RunEvent::Exit);
    assert_eq!(setup.store().position(article).unwrap(), 758);
}

#[test]
fn a_place_that_was_saved_counts_more_than_an_older_note() {
    let (setup, running, article) = listening();
    running.hears("note_position", article, 758.0);
    running.hears("save_position", article, 5.0);
    let store = setup.store();
    // As when its story changes. Nothing of before comes back.
    store.set_position(article, 9).unwrap();
    on_event(&running.app, RunEvent::Exit);
    assert_eq!(store.position(article).unwrap(), 9);
}

/// Another program can keep the database for long. Nobody waits for that at the end.
#[test]
fn the_app_ends_soon_also_when_the_place_cannot_be_written() {
    let (setup, running, article) = listening();
    running.hears("note_position", article, 758.0);
    let other = rusqlite::Connection::open(setup.folder.0.join("feedstone.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let start = Instant::now();
    on_event(&running.app, RunEvent::Exit);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "it waits for about 1"
    );
    other.execute_batch("COMMIT").unwrap();
}

/// Home picks its articles when it is loaded, and the UI loads it when it hears of a change.
#[test]
fn articles_that_arrive_while_hidden_take_no_places_in_priority() {
    let setup = Setup::new();
    setup.add("/feed", &pier(1));
    let app = setup.app.handle();
    hide(app);
    let before = setup.changes();
    setup.serve("/feed", xml(&pier(3)));
    setup.call("refresh", json!({})).unwrap();
    assert_eq!(setup.store().latest(10).unwrap().len(), 3, "they arrived");
    assert_eq!(setup.changes(), before, "the UI hears nothing");
    show(app).unwrap();
    assert!(setup.changes() > before, "now it does");
}

/// The user closed the window while the library was prepared, or the system loads the page again.
#[test]
fn home_gives_away_no_places_while_the_window_is_closed() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &pier(3));
    let args = json!({ "id": feed, "important": true });
    setup.call("set_feed_important", args).unwrap();
    let app = setup.app.handle();
    hide(app);
    let before = setup.changes();
    let home = setup.home();
    assert_eq!(home["priority"], json!([]));
    assert_eq!(home["rest"].as_array().unwrap().len(), 3);
    assert_eq!(setup.changes(), before);

    show(app).unwrap();
    assert_eq!(setup.changes(), before + 1, "the UI loads it again");
    assert_eq!(setup.home()["priority"].as_array().unwrap().len(), 3);
}

/// Behind the settings, where topics are chosen one by one.
#[test]
fn home_gives_away_no_places_behind_another_screen() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &pier(3));
    let args = json!({ "id": feed, "important": true });
    setup.call("set_feed_important", args).unwrap();
    let before = setup.changes();
    let args = json!({ "cursor": null, "isBehind": true });
    let home = setup.call("home", args).unwrap();
    assert_eq!(home["priority"], json!([]));
    assert_eq!(home["rest"].as_array().unwrap().len(), 3);
    assert_eq!(setup.changes(), before);
    assert_eq!(setup.home()["priority"].as_array().unwrap().len(), 3);
}

#[test]
fn check_feeds_now_checks_them() {
    let setup = Setup::new();
    setup.add("/feed", &pier(1));
    let asked = setup.hits("/feed");
    let id = "icon-refresh".into();
    icon_chosen(setup.app.handle(), MenuEvent { id });
    until("the feed is asked", || setup.hits("/feed") > asked);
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
    // Without the lock it would run for good, and that ends with the tests.
    let run_it = |app| run_one_copy(app, Duration::ZERO, on_event);
    let (handle, ended) = run(options(&folder.0), run_it);
    ended.recv_timeout(LONG).expect("the second copy ends");
    assert!(handle.get_webview_window("main").is_none());
    assert!(!folder.0.join("feedstone.db").exists());
}

/// Otherwise nobody learns why it ended, such as who develops it.
#[test]
fn a_second_copy_says_why_it_ends() {
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "life::a_second_copy_does_not_open_the_store"])
        .arg("--nocapture")
        .output()
        .unwrap();
    assert!(output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    let lines = said.lines().filter(|line| line.contains("already runs"));
    assert_eq!(lines.count(), 1, "{said}");
}

#[test]
fn a_running_app_holds_the_lock() {
    let folder = Folder::new();
    let run_it = |app| run_one_copy(app, Duration::ZERO, on_event);
    let (app, _) = run(options(&folder.0), run_it);
    window_opens(&app);
    assert!(take_lock(&folder.0, Duration::ZERO).unwrap().is_none());
}

#[test]
fn an_app_waits_for_the_one_that_ends() {
    let folder = Folder::new();
    let old = take_lock(&folder.0, Duration::ZERO).unwrap().unwrap();
    let run_it = |app| run_one_copy(app, LONG, on_event);
    let (app, _) = run(options(&folder.0), run_it);
    // Long enough to look at the lock. On a slow computer it finds it free, and the test says less.
    thread::sleep(Duration::from_millis(300));
    assert!(app.get_webview_window("main").is_none());
    drop(old);
    window_opens(&app);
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
        .args(["--exact", "life::holds_the_lock_until_it_is_killed"])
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

/// An app that was opened at login. Until it is shown it has no window.
struct Hidden {
    app: AppHandle<MockRuntime>,
    ended: Receiver<()>,
}

impl Hidden {
    fn start(options: Options, has_icon: bool) -> Hidden {
        let options = Options {
            is_hidden: true,
            ..options
        };
        let (ready, is_ready) = mpsc::channel();
        let (app, ended) = run(options, move |app| {
            // As if it had its icon in the menu bar, which the real app makes before this event.
            if has_icon {
                icon_is_there(app.handle());
            }
            app.run(move |app, event| {
                let starts = matches!(event, RunEvent::Ready);
                on_event(app, event);
                if starts {
                    let _ = ready.send(());
                }
            });
        });
        // Before the app runs, the mock runtime does a task for the main thread at once, on the thread
        // that asks. So only this event tells that the app has started.
        is_ready.recv_timeout(LONG).expect("the app starts");
        Hidden { app, ended }
    }

    fn on_main_thread(&self, act: impl FnOnce(&AppHandle<MockRuntime>) + Send + 'static) {
        let (send, done) = mpsc::channel();
        let app = self.app.clone();
        let act = move || {
            act(&app);
            let _ = send.send(());
        };
        self.app.run_on_main_thread(act).unwrap();
        done.recv_timeout(LONG).unwrap();
    }

    fn choose(&self, id: &'static str) {
        self.on_main_thread(move |app| icon_chosen(app, MenuEvent { id: id.into() }));
    }

    fn has_window(&self) -> bool {
        self.app.get_webview_window("main").is_some()
    }

    /// Opens it as a person does.
    fn open(self) -> Running {
        self.choose("icon-open");
        let window = self.app.get_webview_window("main").expect("it opens");
        let Hidden { app, ended } = self;
        Running { app, window, ended }
    }
}

/// Also at the first start ever, without any feed.
#[test]
fn an_app_that_starts_hidden_has_no_window_until_it_is_opened() {
    let folder = Folder::new();
    let hidden = Hidden::start(options(&folder.0), true);
    assert!(!hidden.has_window());
    assert!(!is_shown(&hidden.app));
    assert!(hidden.ended.try_recv().is_err());

    let running = hidden.open();
    assert!(is_shown(&running.app));
    assert_eq!(running.call("feeds", json!({})), Ok(json!([])));
    running.close();
    assert!(!is_shown(&running.app));
    show(&running.app).unwrap();
    assert!(is_shown(&running.app));
    assert_eq!(running.app.webview_windows().len(), 1);
    assert!(running.ended.try_recv().is_err());
}

/// Nobody would find the app.
#[test]
fn without_an_icon_an_app_that_starts_hidden_opens_its_window() {
    let folder = Folder::new();
    let hidden = Hidden::start(options(&folder.0), false);
    assert!(hidden.has_window());
    assert!(is_shown(&hidden.app));
}

/// "Open at login" says that it starts without a window, so it stays until the user has seen one.
#[test]
fn without_keep_running_a_hidden_app_stays_until_its_window_was_closed() {
    let folder = Folder::new();
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    let mut settings = store.settings().unwrap();
    settings.keep_running = false;
    store.save_settings(&settings).unwrap();
    drop(store);
    let hidden = Hidden::start(options(&folder.0), true);
    // Again, and here, so that the setting is known afterwards.
    start(&hidden.app);
    hidden.on_main_thread(|_| ());
    assert!(hidden.ended.try_recv().is_err());
    let running = hidden.open();
    running.close();
    running.ended.recv_timeout(LONG).expect("the app ends");
}

/// The first look of the day, and all others, while nobody has seen the window.
#[test]
fn what_arrives_before_the_first_window_waits_for_it() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &pier(1));
    let args = json!({ "id": feed, "important": true });
    setup.call("set_feed_important", args).unwrap();
    setup.serve("/feed", xml(&pier(4)));
    let port = setup.server.address().port();
    let fetcher = Fetcher::new(HashSet::from([("127.0.0.1".into(), port)]));
    let options = Options {
        fetcher,
        ..options(&setup.folder.0)
    };
    let hidden = Hidden::start(options, true);
    let store = setup.store();
    until("the articles arrive", || {
        hidden.choose("icon-refresh");
        store.latest(10).unwrap().len() == 4
    });
    assert!(!hidden.has_window());
    let running = hidden.open();
    let home = running
        .call("home", json!({ "cursor": null, "isBehind": false }))
        .unwrap();
    let priority = json!({ "items": home["priority"] });
    let mut seen = titles(&priority);
    seen.sort_unstable();
    let expected = ["Article 0", "Article 1", "Article 2", "Article 3"];
    assert_eq!(seen, expected);
}

/// The system can open the app at login, and the user or the system once more.
#[test]
fn a_second_hidden_copy_ends_without_a_window() {
    let folder = Folder::new();
    let _first = take_lock(&folder.0, Duration::ZERO).unwrap().unwrap();
    let options = Options {
        is_hidden: true,
        ..options(&folder.0)
    };
    let run_it = |app| run_one_copy(app, Duration::ZERO, on_event);
    let (app, ended) = run(options, run_it);
    ended.recv_timeout(LONG).expect("the second copy ends");
    assert!(app.get_webview_window("main").is_none());
    assert!(!folder.0.join("feedstone.db").exists());
}
