//! Connecting a sync server through the commands, with secrets in memory and servers on this computer.

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use feedstone_core::secrets::{InMemory, Secret, SecretError, SecretId, SecretKind, Secrets};
use feedstone_desktop::{Dialogs, Options, Question, SecretStore};
use serde_json::{Value, json};
use tauri::{
    App, Listener, WebviewWindow, WebviewWindowBuilder,
    test::{MockRuntime, mock_builder},
};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::path};

use crate::common::{
    Answers, Folder, call, context_without_icon, new_server, options, until, wait,
};

const PASSWORD: &str = "hunter2-correct";
const FRESHRSS: &str = "SID=ana/tok3n\nLSID=null\nAuth=ana/tok3n\n";
const LOGIN: &str = "/accounts/ClientLogin";

/// The app with what the test controls.
pub struct Synced {
    pub window: WebviewWindow<MockRuntime>,
    _app: App<MockRuntime>,
    pub dialogs: Arc<Answers>,
    pub secrets: Arc<InMemory>,
    /// The names and contents of all events of ours.
    pub events: Arc<Mutex<Vec<String>>>,
    pub folder: Folder,
}

impl Synced {
    pub fn new() -> Synced {
        Self::open("dev.feedstone.app.local", Folder::new(), Arc::default())
    }

    pub fn open(identifier: &str, folder: Folder, secrets: Arc<InMemory>) -> Synced {
        let dialogs = Arc::new(Answers::default());
        dialogs.agree(true);
        Self::with(
            identifier,
            folder,
            secrets.clone(),
            secrets,
            dialogs.clone(),
            dialogs,
        )
    }

    pub fn with(
        identifier: &str,
        folder: Folder,
        secrets: Arc<InMemory>,
        store: Arc<dyn Secrets>,
        dialogs: Arc<Answers>,
        asked: Arc<dyn Dialogs>,
    ) -> Synced {
        let options = Options {
            dialogs: Some(asked),
            secrets: SecretStore::with(store),
            ..options(&folder.0)
        };
        let mut context = context_without_icon();
        context.config_mut().identifier = identifier.into();
        let app = feedstone_desktop::build_as(mock_builder(), options, context).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        for name in ["articles-changed", "pictures-changed", "update-changed"] {
            let events = events.clone();
            app.listen(name, move |event| {
                events.lock().unwrap().push(event.payload().to_owned());
            });
        }
        let window = WebviewWindowBuilder::new(&app, "main", Default::default());
        let window = window.build().unwrap();
        feedstone_desktop::catch_up(app.handle());
        Synced {
            window,
            _app: app,
            dialogs,
            secrets,
            events,
            folder,
        }
    }

    pub fn restart(self) -> Synced {
        let Synced {
            folder, secrets, ..
        } = self;
        Self::open("dev.feedstone.app.local", folder, secrets)
    }

    pub fn call(&self, command: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, command, args)
    }

    fn connect(&self, address: &str) -> Result<Value, Value> {
        self.call("connect_server", login(address))
    }

    fn status(&self) -> Value {
        self.call("sync_status", json!({})).unwrap()
    }

    fn password(&self, address: &str) -> Option<String> {
        let id = place(address);
        let secret = self.secrets.get(&id).unwrap();
        secret.map(|secret| secret.reveal().to_owned())
    }

    fn assert_nothing(&self, address: &str) {
        let nothing = json!({ "server": null, "passwordLeft": false });
        assert_eq!(self.status(), nothing);
        assert_eq!(self.password(address), None);
    }
}

fn place(address: &str) -> SecretId {
    SecretId::new(SecretKind::SyncServer, format!("{address}/ ana")).unwrap()
}

fn login(address: &str) -> Value {
    json!({ "address": address, "name": "ana", "password": PASSWORD })
}

fn connected() -> Result<Value, Value> {
    Ok(json!({ "type": "connected" }))
}

fn serve(server: &MockServer, at: &str, answer: ResponseTemplate) {
    wait(Mock::given(path(at)).respond_with(answer).mount(server));
}

fn text(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(body)
}

/// What connecting asks for, below this path.
fn serve_freshrss(server: &MockServer, at: &str) {
    serve(server, &format!("{at}{LOGIN}"), text(FRESHRSS));
    serve(server, &format!("{at}/reader/api/0/token"), text("t0ken"));
}

fn freshrss() -> MockServer {
    let server = new_server();
    serve_freshrss(&server, "");
    server
}

pub fn hits(server: &MockServer) -> usize {
    wait(server.received_requests()).unwrap().len()
}

#[test]
fn a_server_is_connected_and_disconnected() {
    let (app, server) = (Synced::new(), freshrss());
    let uri = server.uri();
    app.assert_nothing(&uri);
    assert_eq!(app.connect(&uri), connected());
    let shown = json!({
        "server": { "kind": "freshrss", "address": format!("{uri}/"), "name": "ana", "waits": null,
            "needsChoice": true },
        "passwordLeft": false,
    });
    assert_eq!(app.status(), shown);
    let app = app.restart();
    assert_eq!(app.status(), shown);
    assert_eq!(app.password(&uri).as_deref(), Some(PASSWORD));
    // The login and the token. Neither the start nor the status asked the server.
    assert_eq!(hits(&server), 2);
    for _ in 0..2 {
        assert_eq!(app.call("disconnect_server", json!({})), Ok(json!(null)));
        app.assert_nothing(&uri);
    }
}

#[test]
fn connecting_needs_the_question() {
    let (app, server) = (Synced::new(), freshrss());
    app.dialogs.agree(false);
    assert_eq!(app.connect(&server.uri()), Ok(json!(null)));
    let question = format!("connect {}/ false", server.uri());
    assert_eq!(app.dialogs.take_asked(), [question.as_str()]);
    // A script could ask again until the user clicks the wrong button.
    assert_eq!(app.connect(&server.uri()), Err(json!("too_soon")));
    assert!(app.dialogs.take_asked().is_empty());
    assert_eq!(hits(&server), 0);
    app.assert_nothing(&server.uri());
}

#[test]
fn a_refused_question_keeps_the_password() {
    let (app, server, other) = (Synced::new(), freshrss(), freshrss());
    app.connect(&server.uri()).unwrap();
    let before = app.status();
    app.dialogs.agree(false);
    assert_eq!(app.connect(&other.uri()), Ok(json!(null)));
    assert_eq!(app.status(), before);
    assert_eq!(app.password(&server.uri()).as_deref(), Some(PASSWORD));
    assert_eq!(hits(&other), 0);
}

/// Each program at an address is another one, so neither the yes nor the password goes on to the next.
#[test]
fn another_path_asks_again() {
    let (app, server) = (Synced::new(), new_server());
    for at in ["/a", "/b"] {
        serve_freshrss(&server, at);
        let address = format!("{}{at}", server.uri());
        assert_eq!(app.connect(&address), connected());
        let question = format!("connect {address} false");
        assert_eq!(app.dialogs.take_asked(), [question.as_str()]);
    }
    // Also for the same one: the password is sent once more.
    let address = format!("{}/b", server.uri());
    app.connect(&address).unwrap();
    assert_eq!(app.dialogs.take_asked().len(), 1);
}

#[test]
fn the_address_of_the_site_finds_freshrss() {
    let (app, server) = (Synced::new(), new_server());
    let below = format!("{}/api/greader.php", server.uri());
    let suggested = json!({ "type": "suggestion", "address": below });
    assert_eq!(app.connect(&server.uri()), Ok(suggested));
    app.assert_nothing(&server.uri());
    // It is only an address until the user agrees to it.
    let sent = wait(server.received_requests()).unwrap();
    assert!(sent.iter().all(|sent| sent.url.path() == LOGIN));
    app.dialogs.take_asked();

    assert_eq!(app.connect(&below), Err(json!("not_found")));
    let question = format!("connect {below} false");
    assert_eq!(app.dialogs.take_asked(), [question.as_str()]);
    serve_freshrss(&server, "/api/greader.php");
    assert_eq!(app.connect(&below), connected());
}

#[test]
fn what_cannot_work_is_not_asked() {
    let app = Synced::new();
    for (address, name, password, code) in [
        ("nonsense", "ana", PASSWORD, "invalid_link"),
        ("https://ana:x@1.1.1.1/", "ana", PASSWORD, "invalid_link"),
        ("https://1.1.1.1/?a=b", "ana", PASSWORD, "invalid_link"),
        ("http://1.1.1.1/", "ana", PASSWORD, "needs_https"),
        ("https://1.1.1.1/", "", PASSWORD, "wrong_login"),
        ("https://1.1.1.1/", "a\nb", PASSWORD, "wrong_login"),
        ("https://1.1.1.1/", "ana", "", "wrong_login"),
    ] {
        let args = json!({ "address": address, "name": name, "password": password });
        let answer = app.call("connect_server", args);
        assert_eq!(answer, Err(json!(code)), "{address} {name}");
    }
    assert!(app.dialogs.take_asked().is_empty());
}

#[test]
fn a_server_that_does_not_take_the_login_has_a_code() {
    let app = Synced::new();
    let elsewhere = ResponseTemplate::new(302).insert_header("location", "https://evil.example/");
    for (answer, code) in [
        (ResponseTemplate::new(401), "wrong_login"),
        (text("SID=a\nLSID=b\nAuth=c"), "unknown_server"),
        (text("<script>hunter2</script>"), "unknown_server"),
        (elsewhere, "moved"),
        (ResponseTemplate::new(500), "server"),
    ] {
        let server = new_server();
        serve(&server, LOGIN, answer);
        assert_eq!(app.connect(&server.uri()), Err(json!(code)));
        app.assert_nothing(&server.uri());
    }
}

#[test]
fn a_store_that_refuses_connects_nothing() {
    let (app, server) = (Synced::new(), freshrss());
    for (error, code) in [
        (SecretError::Denied, "no_access"),
        (SecretError::Unavailable, "no_secret_store"),
    ] {
        app.secrets.fail(Some(error));
        assert_eq!(app.connect(&server.uri()), Err(json!(code)));
        app.secrets.fail(None);
        assert_eq!(app.status()["server"], json!(null));
        assert_eq!(app.password(&server.uri()), None);
    }
    app.connect(&server.uri()).unwrap();
    app.secrets.fail(Some(SecretError::Denied));
    let failed = app.call("disconnect_server", json!({}));
    assert_eq!(failed, Err(json!("no_access")));
    let left = json!({ "server": null, "passwordLeft": true });
    assert_eq!(app.status(), left);
    app.secrets.fail(None);
    let app = app.restart();
    until("the password is deleted", || {
        app.password(&server.uri()).is_none()
    });
    until("the note is gone", || {
        app.status()["passwordLeft"] == json!(false)
    });
}

/// Counts the deletes: with a locked Keychain, macOS asks for each.
struct Counted(Arc<InMemory>, AtomicUsize);

impl Secrets for Counted {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.0.set(id, secret)
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.0.get(id)
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.delete(id)
    }
}

/// A script in the UI could disconnect again and again, also many times at once.
#[test]
fn after_a_refused_delete_macos_is_left_alone_for_a_while() {
    let secrets = Arc::new(InMemory::default());
    let counted = Arc::new(Counted(secrets.clone(), AtomicUsize::new(0)));
    let answers = Arc::new(Answers::default());
    answers.agree(true);
    let app = Synced::with(
        "dev.feedstone.app.local",
        Folder::new(),
        secrets,
        counted.clone(),
        answers.clone(),
        answers.clone(),
    );
    let server = freshrss();
    app.connect(&server.uri()).unwrap();
    app.secrets.fail(Some(SecretError::Denied));
    let window = &app.window;
    let disconnect = || call(window, "disconnect_server", json!({}));
    let mut said: Vec<_> = thread::scope(|scope| {
        let all: Vec<_> = (0..8).map(|_| scope.spawn(disconnect)).collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    said.push(disconnect());
    let refused = said.iter().filter(|one| **one == Err(json!("no_access")));
    assert_eq!(refused.count(), 1, "{said:?}");
    let waits = said.iter().filter(|one| **one == Err(json!("too_soon")));
    assert_eq!(waits.count(), 8, "{said:?}");
    assert_eq!(counted.1.load(Ordering::SeqCst), 1);
    // The server is forgotten at once all the same.
    let left = json!({ "server": null, "passwordLeft": true });
    assert_eq!(app.status(), left);

    // The user unlocks the Keychain, which takes a moment, and clicks again.
    app.secrets.fail(None);
    answers.rest();
    assert_eq!(disconnect(), Ok(json!(null)));
    assert_eq!(app.status()["passwordLeft"], json!(false));
    assert_eq!(app.password(&server.uri()), None);
}

/// The Keychain works again, as the new password shows, so the user need not wait to disconnect.
#[test]
fn after_connecting_the_pause_of_a_refused_delete_is_over() {
    let (app, server) = (Synced::new(), freshrss());
    app.connect(&server.uri()).unwrap();
    app.secrets.fail(Some(SecretError::Denied));
    let disconnect = || app.call("disconnect_server", json!({}));
    assert_eq!(disconnect(), Err(json!("no_access")));
    app.secrets.fail(None);
    assert_eq!(disconnect(), Err(json!("too_soon")));
    assert_eq!(app.connect(&server.uri()), connected());
    assert_eq!(disconnect(), Ok(json!(null)));
    app.assert_nothing(&server.uri());
}

const NOBODY: &str = "00000000-0000-0000-0000-000000000000";

fn feeds(server: &MockServer, urls: &[&str]) {
    let feeds = urls.iter().enumerate();
    let feeds: Vec<_> = feeds
        .map(|(n, url)| json!({ "id": format!("feed/{n}"), "url": url, "title": "T" }))
        .collect();
    let list = ResponseTemplate::new(200).set_body_json(json!({ "subscriptions": feeds }));
    serve(server, "/reader/api/0/subscription/list", list);
}

/// Everything that Task 7 needs for its screen, and nothing goes anywhere by itself.
#[test]
fn the_user_compares_chooses_and_answers() {
    let (app, server) = (Synced::new(), freshrss());
    assert_eq!(app.call("server_feeds", json!({})), Ok(json!(null)));
    assert_eq!(
        app.call("compare_server", json!({})),
        Err(json!("not_connected"))
    );
    app.connect(&server.uri()).unwrap();
    // At home, so that nothing is asked for it.
    let urls: Vec<_> = (0..101).map(|n| format!("http://10.0.0.1/{n}")).collect();
    feeds(
        &server,
        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
    );

    let mut seen = app.call("compare_server", json!({})).unwrap();
    let connection = seen["connection"].take();
    let expected = json!({
        "connection": null, "here": 0, "there": 101, "shared": 0, "new": 101,
        "toSend": [], "unanswered": [], "leftOut": 0,
    });
    assert_eq!(seen, expected);
    assert_eq!(app.status()["server"]["needsChoice"], json!(true));
    assert_eq!(app.call("feeds", json!({})), Ok(json!([])));

    // Of another connection, or of none.
    let choose = |connection: &Value, choice: &str, seen: usize| {
        let args = json!({ "connection": connection, "choice": choice, "seen": seen });
        app.call("choose_first_sync", args)
    };
    for wrong in [NOBODY, "nonsense"] {
        assert_eq!(
            choose(&json!(wrong), "both", 101),
            Err(json!("not_connected"))
        );
    }
    assert!(choose(&connection, "nonsense", 101).is_err());
    // The screen was made when there was only one.
    let taken = choose(&connection, "take", 1);
    assert_eq!(taken, Ok(json!({ "added": 0, "waiting": 101 })));
    assert_eq!(app.status()["server"]["needsChoice"], json!(false));
    assert_eq!(
        choose(&connection, "both", 101),
        Err(json!("not_connected"))
    );

    let notes = app.call("server_feeds", json!({})).unwrap();
    assert_eq!(notes["connection"], connection);
    for none in ["gone", "knownPrivate", "notTaken", "maybeSame"] {
        assert_eq!(notes[none], json!([]));
    }
    let waiting = notes["waiting"].as_array().unwrap();
    assert_eq!(
        (waiting.len(), &waiting[0]["host"]),
        (101, &json!("10.0.0.1"))
    );
    let answer = |ids: Value, let_in: bool| {
        let args = json!({ "connection": connection, "ids": ids, "letIn": let_in });
        app.call("answer_new_feeds", args)
    };
    let id = |n: usize| waiting[n]["id"].clone();
    assert_eq!(answer(json!([id(0), "nonsense"]), true), Ok(json!(1)));
    assert_eq!(answer(json!([id(0), id(1)]), false), Ok(json!(2)));
    let left = app.call("server_feeds", json!({})).unwrap();
    assert_eq!(left["waiting"].as_array().unwrap().len(), 99);
    for remove in [true, false] {
        let args =
            json!({ "connection": connection, "ids": [NOBODY, "nonsense"], "remove": remove });
        assert_eq!(app.call("answer_gone_feeds", args), Ok(json!(0)));
        let args = json!({ "connection": NOBODY, "ids": [], "remove": remove });
        assert_eq!(
            app.call("answer_gone_feeds", args),
            Err(json!("not_connected"))
        );
    }
}

#[test]
fn the_feeds_that_come_with_the_choice_are_there_at_once() {
    let (app, server) = (Synced::new(), freshrss());
    app.connect(&server.uri()).unwrap();
    feeds(&server, &["http://10.0.0.1/feed"]);
    let seen = app.call("compare_server", json!({})).unwrap();
    app.events.lock().unwrap().clear();
    let args = json!({ "connection": seen["connection"], "choice": "both", "seen": seen["new"] });
    let taken = app.call("choose_first_sync", args);
    assert_eq!(taken, Ok(json!({ "added": 1, "waiting": 0 })));
    let feeds = app.call("feeds", json!({})).unwrap();
    assert_eq!(feeds.as_array().unwrap().len(), 1);
    assert!(!app.events.lock().unwrap().is_empty());
    // It was tried like any new feed, and its address needs a permission.
    until("it was tried", || {
        app.call("feeds", json!({})).unwrap()[0]["lastError"] == json!("blocked_address")
    });
}

#[test]
fn a_server_that_waits_for_the_user_compares_nothing() {
    let (app, server) = (Synced::new(), new_server());
    let mock = Mock::given(path(LOGIN))
        .respond_with(text(FRESHRSS))
        .up_to_n_times(1);
    wait(mock.mount(&server));
    serve(&server, "/reader/api/0/token", text("t0ken"));
    serve(&server, LOGIN, ResponseTemplate::new(401));
    app.connect(&server.uri()).unwrap();
    let app = app.restart();
    assert_eq!(
        app.call("compare_server", json!({})),
        Err(json!("wrong_login"))
    );
    assert_eq!(app.status()["server"]["waits"], json!("refused"));
    let hits_before = hits(&server);
    assert_eq!(app.call("compare_server", json!({})), Err(json!("waits")));
    assert_eq!(hits(&server), hits_before);
}

/// Says when a question opens, and leaves it open until the test lets it go.
struct Open {
    opened: Mutex<mpsc::Sender<()>>,
    close: Mutex<mpsc::Receiver<()>>,
}

impl Open {
    fn new() -> (Arc<Open>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (opened, is_open) = mpsc::channel();
        let (closes, close) = mpsc::channel();
        let open = Open {
            opened: Mutex::new(opened),
            close: Mutex::new(close),
        };
        (Arc::new(open), is_open, closes)
    }

    fn wait(&self) {
        self.opened.lock().unwrap().send(()).unwrap();
        self.close.lock().unwrap().recv().unwrap();
    }
}

struct OpenDialogs(Arc<Open>);

impl Dialogs for OpenDialogs {
    fn pick_opml(&self) -> Option<PathBuf> {
        None
    }

    fn save_opml(&self) -> Option<PathBuf> {
        None
    }

    fn confirm(&self, _: Question) -> bool {
        self.0.wait();
        true
    }
}

struct OpenSecrets(Arc<InMemory>, Arc<Open>);

impl Secrets for OpenSecrets {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.1.wait();
        self.0.set(id, secret)
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.0.get(id)
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.0.delete(id)
    }
}

/// While the question of the app is open, another one does not open, and all else goes on.
#[test]
fn a_question_that_stays_open_stops_nothing_else() {
    let (open, is_open, close) = Open::new();
    let secrets = Arc::<InMemory>::default();
    let app = Synced::with(
        "dev.feedstone.app.local",
        Folder::new(),
        secrets.clone(),
        secrets,
        Arc::default(),
        Arc::new(OpenDialogs(open)),
    );
    let (server, other) = (freshrss(), freshrss());
    let window = &app.window;
    thread::scope(|scope| {
        let connecting = scope.spawn(|| call(window, "connect_server", login(&server.uri())));
        is_open.recv().unwrap();
        assert_eq!(app.connect(&other.uri()), Ok(json!(null)));
        app.assert_nothing(&server.uri());
        assert_eq!(app.call("disconnect_server", json!({})), Ok(json!(null)));
        assert_eq!(hits(&server) + hits(&other), 0);
        // The user agrees after that, so this is what they want last.
        close.send(()).unwrap();
        assert_eq!(connecting.join().unwrap(), connected());
    });
    assert_eq!(app.password(&server.uri()).as_deref(), Some(PASSWORD));
}

#[test]
fn disconnecting_while_macos_asks_leaves_no_password() {
    let (open, is_open, close) = Open::new();
    let secrets = Arc::<InMemory>::default();
    let answers = Arc::new(Answers::default());
    answers.agree(true);
    let app = Synced::with(
        "dev.feedstone.app.local",
        Folder::new(),
        secrets.clone(),
        Arc::new(OpenSecrets(secrets, open)),
        answers.clone(),
        answers,
    );
    let server = freshrss();
    let window = &app.window;
    thread::scope(|scope| {
        let connecting = scope.spawn(|| call(window, "connect_server", login(&server.uri())));
        is_open.recv().unwrap();
        // Nothing seems wrong meanwhile, and the app answers.
        app.assert_nothing(&server.uri());
        let disconnecting = scope.spawn(|| call(window, "disconnect_server", json!({})));
        until("it is no longer being connected", || {
            app.status()["passwordLeft"] == json!(true)
        });
        close.send(()).unwrap();
        assert_eq!(connecting.join().unwrap(), Ok(json!(null)));
        assert_eq!(disconnecting.join().unwrap(), Ok(json!(null)));
    });
    app.assert_nothing(&server.uri());
}

/// A server that says all it hears again, and one that takes the login. Every command is called, and no
/// answer, event or file has the password.
#[test]
fn the_password_goes_in_and_never_comes_out() {
    let app = Synced::new();
    let echo = new_server();
    let says_again = |request: &Request| {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        ResponseTemplate::new(403)
            .insert_header("x-echo", PASSWORD)
            .set_body_string(body)
    };
    wait(
        Mock::given(path(LOGIN))
            .respond_with(says_again)
            .mount(&echo),
    );
    let server = freshrss();
    let mut answers = vec![
        app.connect(&echo.uri()),
        app.connect(&format!("https://ana:{PASSWORD}@1.1.1.1/")),
        app.connect(&server.uri()),
    ];
    assert_eq!(answers[2], connected());
    // What the page sends is wrong, and Tauri itself answers with a sentence.
    for password in [json!([PASSWORD]), json!({ PASSWORD: 1 }), json!(null)] {
        let args = json!({ "address": server.uri(), "name": "ana", "password": password });
        let answer = app.call("connect_server", args);
        assert!(answer.is_err());
        answers.push(answer);
    }
    for command in crate::config::COMMANDS {
        // These end the app, open a window or reach the network.
        if ![
            "restart_to_update",
            "check_for_updates",
            "disconnect_server",
        ]
        .contains(&command)
        {
            answers.push(app.call(command, json!({})));
        }
    }
    answers.push(app.call("disconnect_server", json!({})));
    let events = app.events.lock().unwrap().clone();
    let said = format!("{answers:?} {events:?} {:?}", app.dialogs.take_asked());
    for secret in [PASSWORD, "tok3n", "t0ken"] {
        assert!(!said.contains(secret), "{said}");
    }

    let app = app.restart();
    app.connect(&server.uri()).unwrap();
    let mut read = 0;
    for file in fs::read_dir(&app.folder.0).unwrap() {
        let file = file.unwrap().path();
        if !file.is_file() {
            continue;
        }
        let bytes = fs::read(&file).unwrap();
        for secret in [PASSWORD, "tok3n", "t0ken"] {
            let mut parts = bytes.windows(secret.len());
            assert!(!parts.any(|part| part == secret.as_bytes()), "{file:?}");
        }
        read += 1;
    }
    assert!(read > 0);
}

/// Whatever its UI shows. A script in its page could call them.
#[test]
fn the_stable_app_refuses_every_command() {
    let server = freshrss();
    let app = Synced::open("dev.feedstone.app", Folder::new(), Arc::default());
    for (command, args) in [
        ("sync_status", json!({})),
        ("connect_server", login(&server.uri())),
        ("disconnect_server", json!({})),
        ("compare_server", json!({})),
        (
            "choose_first_sync",
            json!({ "connection": NOBODY, "choice": "both", "seen": 0 }),
        ),
        ("server_feeds", json!({})),
        (
            "answer_gone_feeds",
            json!({ "connection": NOBODY, "ids": [], "remove": true }),
        ),
        (
            "answer_new_feeds",
            json!({ "connection": NOBODY, "ids": [], "letIn": true }),
        ),
    ] {
        let answer = app.call(command, args);
        assert_eq!(answer, Err(json!("not_allowed")), "{command}");
    }
    assert!(app.dialogs.take_asked().is_empty());
    assert_eq!(hits(&server), 0);
    assert_eq!(app.password(&server.uri()), None);

    let app = Synced::open("dev.feedstone.app.dev", Folder::new(), Arc::default());
    assert_eq!(app.connect(&server.uri()), connected());
}
