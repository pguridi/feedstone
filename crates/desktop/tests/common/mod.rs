//! Helpers for the tests of the shell. Each test uses only some of them.
#![allow(dead_code)]

use std::{
    collections::HashSet,
    env, fs, io, mem,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

use feedstone_core::{fetch::Fetcher, secrets::InMemory, store::Store};
use feedstone_desktop::{
    Dialogs, Options, Question, SecretStore, UpdateOptions, icon_is_there, on_event,
};
use jiff::{Timestamp, fmt::rfc2822, tz::TimeZone};
use libtest_mimic::{Arguments, Trial};
use serde_json::{Value, json};
use tauri::{
    App, AppHandle, Context, Listener, Manager, WebviewWindow, WebviewWindowBuilder,
    ipc::{CallbackFn, InvokeBody},
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};
use url::Url;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

mod folder;
pub use folder::Folder;

/// Runs a test on the main thread, and only when it is asked for: `cargo nextest` first asks each program
/// for its tests.
pub fn run_on_main_thread(name: &str, test: fn()) {
    let test = Trial::test(name, move || {
        test();
        Ok(())
    });
    let mut arguments = Arguments::from_args();
    // One at a time runs on the main thread.
    arguments.test_threads = Some(1);
    libtest_mimic::run(&arguments, vec![test]).exit();
}

/// A process that ends with the test, also when the test fails.
pub struct Killed(pub Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Answers instead of a person. At first it cancels and refuses everything.
#[derive(Default)]
pub struct Answers {
    pub file: Mutex<Option<PathBuf>>,
    pub agrees: AtomicBool,
    /// What was asked, in order: a question, or "open" or "save" for a file.
    pub asked: Mutex<Vec<String>>,
}

impl Answers {
    fn note(&self, what: String) {
        self.asked.lock().unwrap().push(what);
    }

    pub fn take_asked(&self) -> Vec<String> {
        mem::take(&mut self.asked.lock().unwrap())
    }

    pub fn choose(&self, file: impl Into<PathBuf>) {
        *self.file.lock().unwrap() = Some(file.into());
    }

    /// Waits until the app asks again after a refusal.
    pub fn rest(&self) {
        thread::sleep(Duration::from_millis(5_100));
    }

    pub fn agree(&self, agrees: bool) {
        self.agrees.store(agrees, Ordering::SeqCst);
    }
}

impl Dialogs for Answers {
    fn pick_opml(&self) -> Option<PathBuf> {
        self.note("open".into());
        self.file.lock().unwrap().clone()
    }

    fn save_opml(&self) -> Option<PathBuf> {
        self.note("save".into());
        self.file.lock().unwrap().clone()
    }

    fn confirm(&self, question: Question) -> bool {
        self.note(match question {
            Question::AllowAddress { host, port } => format!("allow {host} {port}"),
            Question::ExportPrivate { count } => format!("export {count}"),
            Question::ConnectServer {
                address,
                is_encrypted,
            } => format!("connect {address} {is_encrypted}"),
            // The words of these are tested where they are made.
            question => format!("{question:?}"),
        });
        self.agrees.load(Ordering::SeqCst)
    }
}

/// An app that keeps its data in this folder, reaches no private address, opens no browser and cannot
/// open at login. It has no secrets and forgets those it gets. It refreshes on each click, however soon.
pub fn options(folder: &Path) -> Options {
    Options {
        folder: Some(folder.to_owned()),
        fetcher: Fetcher::new(HashSet::new()),
        browser: Arc::new(|_: &Url| Ok(())),
        dialogs: Some(Arc::new(Answers::default())),
        secrets: SecretStore::with(Arc::new(InMemory::default())),
        updates: UpdateOptions::new(Fetcher::new(HashSet::new())),
        login: None,
        is_hidden: false,
        refresh_wait: Duration::ZERO,
    }
}

/// The app as it is, but without its icon. While an app runs, a development build of Tauri on macOS
/// gives the icon to the system, also when the runtime is a mock, and that fails outside the main
/// thread.
pub fn context_without_icon() -> Context<MockRuntime> {
    let mut real = feedstone_desktop::context::<MockRuntime>();
    let mut context = mock_context(noop_assets());
    mem::swap(context.config_mut(), real.config_mut());
    mem::swap(context.package_info_mut(), real.package_info_mut());
    mem::swap(
        context.runtime_authority_mut(),
        real.runtime_authority_mut(),
    );
    context
}

/// The app with a local site and its own folder. `opened` holds what went to the browser.
pub struct Setup {
    pub window: WebviewWindow<MockRuntime>,
    pub app: App<MockRuntime>,
    pub opened: Arc<Mutex<Vec<String>>>,
    pub dialogs: Arc<Answers>,
    changes: Arc<AtomicUsize>,
    mocks: AtomicU8,
    pub server: MockServer,
    pub folder: Folder,
}

impl Setup {
    pub fn new() -> Setup {
        Self::open(Folder::new(), || Ok(())).settled()
    }

    /// After its first look for work, of which the UI hears once.
    fn settled(self) -> Setup {
        until("the first look ends", || self.changes() == 1);
        self.changes.store(0, Ordering::SeqCst);
        self
    }

    /// Starts the app on a folder that may have data already.
    pub fn open(folder: Folder, start: fn() -> io::Result<()>) -> Setup {
        let server = new_server();
        let place = ("127.0.0.1".into(), server.address().port());
        Self::with(folder, Fetcher::new(HashSet::from([place])), server, start)
    }

    /// The app without a network: each request fails at once.
    pub fn offline() -> Setup {
        Self::open_offline(Folder::new())
    }

    pub fn open_offline(folder: Folder) -> Setup {
        let fetcher = Fetcher::new(HashSet::new()).https_only(Duration::ZERO);
        Self::with(folder, fetcher, new_server(), || Ok(())).settled()
    }

    pub fn with(
        folder: Folder,
        fetcher: Fetcher,
        server: MockServer,
        start: fn() -> io::Result<()>,
    ) -> Setup {
        let dialogs = Arc::new(Answers::default());
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = opened.clone();
        let options = Options {
            fetcher,
            dialogs: Some(dialogs.clone()),
            browser: Arc::new(move |url: &Url| {
                seen.lock().unwrap().push(url.to_string());
                start()
            }),
            ..options(&folder.0)
        };
        let app = feedstone_desktop::build(mock_builder(), options).unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let count = changes.clone();
        app.listen("articles-changed", move |event| {
            assert_eq!(event.payload(), "null", "the event says nothing");
            count.fetch_add(1, Ordering::SeqCst);
        });
        let window = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        feedstone_desktop::catch_up(app.handle());
        Setup {
            window,
            app,
            opened,
            dialogs,
            changes,
            mocks: AtomicU8::new(0),
            server,
            folder,
        }
    }

    /// Closes the app and starts it again on the same data.
    pub fn restart(self) -> Setup {
        Self::open(self.close(), || Ok(()))
    }

    /// The same without a network, for a library with feeds of the catalogue: they are real.
    pub fn restart_offline(self) -> Setup {
        Self::open_offline(self.close())
    }

    /// Closes the app and keeps its data.
    pub fn close(self) -> Folder {
        self.folder
    }

    pub fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, command, args)
    }

    pub fn url(&self, at: &str) -> String {
        format!("{}{at}", self.server.uri())
    }

    /// Answers at this path, instead of what was there before.
    pub fn serve(&self, at: &str, response: ResponseTemplate) {
        // The lowest number wins.
        let priority = u8::MAX - self.mocks.fetch_add(1, Ordering::SeqCst);
        wait(
            Mock::given(path(at))
                .respond_with(response)
                .with_priority(priority)
                .mount(&self.server),
        );
    }

    /// Serves a feed at a path and adds it. Returns its ID.
    pub fn add(&self, at: &str, feed: &str) -> String {
        self.serve(at, xml(feed));
        let added = self.call("add_feed", json!({ "link": self.url(at) }));
        added.unwrap()["id"].as_str().unwrap().to_owned()
    }

    /// How often a path was asked for.
    pub fn hits(&self, at: &str) -> usize {
        let requests = wait(self.server.received_requests()).unwrap();
        requests.iter().filter(|r| r.url.path() == at).count()
    }

    /// How many times the UI was told that articles changed.
    pub fn changes(&self) -> usize {
        self.changes.load(Ordering::SeqCst)
    }

    /// The same database, for what no command does.
    pub fn store(&self) -> Store {
        Store::open(&self.folder.0.join("feedstone.db")).unwrap()
    }

    /// The first page of Home.
    pub fn home(&self) -> Value {
        self.call("home", json!({ "cursor": null, "isBehind": false }))
            .unwrap()
    }

    pub fn titles(&self) -> Vec<String> {
        let rest = json!({ "items": self.home()["rest"] });
        titles(&rest).into_iter().map(str::to_owned).collect()
    }

    /// The ID of the article with this title.
    pub fn article(&self, title: &str) -> String {
        let home = self.home();
        let cards = home["rest"].as_array().unwrap();
        let card = cards.iter().find(|card| card["title"] == title).unwrap();
        card["id"].as_str().unwrap().to_owned()
    }
}

/// The titles on a page of a list or a search.
pub fn titles(page: &Value) -> Vec<&str> {
    let items = page["items"].as_array().unwrap().iter();
    items.map(|card| card["title"].as_str().unwrap()).collect()
}

/// A server of its own for each app. `MockServer::start` gives the address of an earlier one again,
/// and the loops of the app that used it go on until the tests end: their requests would count here.
pub fn new_server() -> MockServer {
    wait(MockServer::builder().start())
}

pub fn wait<T>(future: impl Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// Waits for something that happens in the background.
/// Changes these settings, through the commands.
pub fn save(window: &WebviewWindow<MockRuntime>, changes: Value) {
    let mut settings = call(window, "settings", json!({})).unwrap();
    for (name, value) in changes.as_object().unwrap() {
        settings[name] = value.clone();
    }
    let args = json!({ "settings": settings });
    call(window, "save_settings", args).unwrap();
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LONG, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

pub fn xml(feed: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(feed, "application/rss+xml")
}

pub fn html(page: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(page, "text/html")
}

pub fn rss(title: &str, items: &str) -> String {
    format!("<rss version=\"2.0\"><channel><title>{title}</title>{items}</channel></rss>")
}

/// An entry of a feed, from an hour before the tests: without a date, or an old one, it would be no
/// news and not in Home. `link` is empty when it has none.
pub fn item(title: &str, link: &str, text: &str) -> String {
    static DATE: OnceLock<String> = OnceLock::new();
    let date = DATE.get_or_init(|| {
        let hour = Duration::from_secs(3600);
        rfc2822::to_string(&(Timestamp::now() - hour).to_zoned_datetime(TimeZone::UTC)).unwrap()
    });
    let link = if link.is_empty() {
        String::new()
    } else {
        format!("<link>{link}</link>")
    };
    format!(
        "<item><guid isPermaLink=\"false\">{title}</guid><title>{title}</title>{link}<pubDate>{date}</pubDate>\
         <description><![CDATA[<p>{text}</p>]]></description></item>"
    )
}

/// Reads a file, with its path from the folder of the crate.
pub fn read_text(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Reads a JSON file, with its path from the folder of the crate.
pub fn read(file: &str) -> Value {
    serde_json::from_str(&read_text(file)).unwrap()
}

/// Calls a command the way the page at `url` does.
pub fn call_from(
    window: &WebviewWindow<MockRuntime>,
    url: &str,
    command: &str,
    args: Value,
) -> Result<Value, Value> {
    let request = request_from(url, command, args);
    get_ipc_response(window, request).map(|body| body.deserialize().unwrap())
}

/// Calls a command the way the UI does.
pub fn call(
    window: &WebviewWindow<MockRuntime>,
    command: &str,
    args: Value,
) -> Result<Value, Value> {
    call_from(window, UI, command, args)
}

/// The call of a command as the UI sends it.
pub fn request(command: &str, args: Value) -> InvokeRequest {
    request_from(UI, command, args)
}

const UI: &str = if cfg!(windows) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};

fn request_from(url: &str, command: &str, args: Value) -> InvokeRequest {
    InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: url.parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    }
}

// An app that runs

/// Far more than anything here needs.
pub const LONG: Duration = Duration::from_secs(20);

fn build(options: Options) -> App<MockRuntime> {
    feedstone_desktop::build_as(mock_builder(), options, context_without_icon()).unwrap()
}

/// An app that runs, on a thread that stands for the main one. It does one thing a second.
pub struct Running {
    pub app: AppHandle<MockRuntime>,
    pub window: WebviewWindow<MockRuntime>,
    pub ended: Receiver<()>,
}

/// Runs an app on a thread of its own. The receiver hears when it has ended.
pub fn run(
    options: Options,
    run: impl FnOnce(App<MockRuntime>) + Send + 'static,
) -> (AppHandle<MockRuntime>, Receiver<()>) {
    let (send, started) = mpsc::channel();
    let (end, ended) = mpsc::channel();
    thread::spawn(move || {
        let app = build(options);
        send.send(app.handle().clone()).unwrap();
        run(app);
        let _ = end.send(());
    });
    (started.recv_timeout(LONG).unwrap(), ended)
}

pub fn window_opens(app: &AppHandle<MockRuntime>) {
    until("the window opens", || {
        app.get_webview_window("main").is_some()
    });
}

impl Running {
    /// As if it had its icon in the menu bar.
    pub fn start(options: Options) -> Running {
        let running = Running::start_without_icon(options);
        icon_is_there(&running.app);
        running
    }

    pub fn start_without_icon(options: Options) -> Running {
        let (app, ended) = run(options, |app| app.run(on_event));
        window_opens(&app);
        let window = app.get_webview_window("main").unwrap();
        Running { app, window, ended }
    }

    /// Closes the window, and waits until the app has dealt with that.
    pub fn close(&self) {
        self.window.close().unwrap();
        self.wait();
    }

    pub fn wait(&self) {
        let (send, done) = mpsc::channel();
        let look = move || {
            let _ = send.send(());
        };
        // An error is that the app has ended.
        let _ = self.app.run_on_main_thread(look);
        let _ = done.recv_timeout(LONG);
    }

    /// What a script in the UI can do too.
    pub fn turn_off_keep_running(&self) {
        save(&self.window, json!({ "keep_running": false }));
    }

    pub fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, command, args)
    }
}
