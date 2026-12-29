//! Connecting, disconnecting and asking, with secrets in memory and servers on this computer.

use std::fs;
use std::sync::{Arc, Mutex};
use std::task::{Context, Waker};
use std::time::Duration;

use feedstone_core::fetch::{AddressError, FetchError, ServerError, server_address};
use feedstone_core::secrets::{InMemory, Secret, SecretError, SecretId, SecretKind, Secrets};
use feedstone_core::store::{NewServer, Server, Stop, Store};
use feedstone_core::sync::connect::{
    ConnectError, Connections, NewLogin, SyncError, Tried, better_address,
};
use feedstone_core::sync::protocol::{Kind, feeds};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::{TestFolder, TestStore};

pub(super) const FRESHRSS: &str = include_str!("freshrss/login.txt");
pub(super) const MINIFLUX: &str = include_str!("miniflux/login.txt");
pub(super) const LOGIN: &str = "/accounts/ClientLogin";
pub(super) const FEEDS: &str = "/reader/api/0/subscription/list";
pub(super) const PASSWORD: &str = "hunter2-correct";

/// The app with its data and secrets. `start` is what it does when it starts.
pub(super) struct App {
    // Before the folder, because Windows removes no open file.
    pub connections: Arc<Connections>,
    pub store: Arc<Store>,
    pub secrets: Arc<InMemory>,
    folder: TestFolder,
}

impl App {
    pub fn new() -> App {
        let TestStore { store, folder } = TestStore::new();
        App::on(store, folder, Arc::default())
    }

    fn on(store: Store, folder: TestFolder, secrets: Arc<InMemory>) -> App {
        let store = Arc::new(store);
        let connections = Arc::new(Connections::new(store.clone()));
        App {
            connections,
            store,
            secrets,
            folder,
        }
    }

    /// Ends the app without a word, as a crash does, and starts it again.
    pub fn restart(self) -> App {
        let App {
            folder, secrets, ..
        } = self;
        let store = Store::open(&folder.join("test.db")).unwrap();
        let app = App::on(store, folder, secrets);
        app.connections.clean_up(&*app.secrets).unwrap();
        app
    }

    pub async fn connect(&self, address: &str, password: &str) -> Result<(), ConnectError> {
        let tried = self.tried(address, password).await.unwrap();
        self.connections.keep(&*self.secrets, tried)
    }

    async fn tried(&self, address: &str, password: &str) -> Result<Tried, ServerError> {
        self.connections.try_login(login(address, password)?).await
    }

    pub fn server(&self) -> Option<Server> {
        self.store.server().unwrap()
    }

    fn address(&self) -> Option<String> {
        self.server().map(|server| server.address.into())
    }

    fn password(&self, address: &str) -> Option<String> {
        read(&*self.secrets, address)
    }

    async fn ask(&self) -> Result<String, SyncError> {
        // As a sync does, which begins after the user chose.
        let chosen = "UPDATE server SET choice = 'both' WHERE choice IS NULL";
        self.sql().execute_batch(chosen).unwrap();
        let session = self.connections.open(&*self.secrets)?;
        session.start_sync().await;
        session.ask(&feeds()).await
    }

    /// The rule that holds whenever nothing runs: each password belongs to the server, and one that seems
    /// connected has its password.
    fn assert_whole(&self, addresses: &[&str]) {
        let server = self.server();
        for address in addresses {
            let is_connected = server
                .as_ref()
                .is_some_and(|server| server.address == server_address(address).unwrap());
            let has_password = self.password(address).is_some();
            assert!(is_connected || !has_password, "{address}: a left password");
            let seems_fine = is_connected && server.as_ref().unwrap().stopped.is_none();
            assert!(!seems_fine || has_password, "{address}: no password");
        }
        assert!(!self.connections.status().unwrap().has_left_password);
    }

    /// The database as another program sees it.
    pub fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.folder.join("test.db")).unwrap()
    }

    /// Notes something of the server.
    fn learn(&self) {
        let row = "INSERT INTO server_feed (there_id, state) VALUES ('feed/5', 'there')";
        self.sql().execute_batch(row).unwrap();
    }

    /// How much is noted.
    fn known(&self) -> u32 {
        self.count("SELECT count(*) FROM server_feed")
    }

    pub fn count(&self, sql: &str) -> u32 {
        self.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    }
}

fn login(address: &str, password: &str) -> Result<NewLogin, ServerError> {
    let password = Secret::new(password).unwrap();
    NewLogin::new(server_address(address)?, "alice", password, true)
}

fn read(secrets: &dyn Secrets, address: &str) -> Option<String> {
    let place = format!("{} alice", server_address(address).unwrap());
    let id = SecretId::new(SecretKind::SyncServer, place).unwrap();
    let secret = secrets.get(&id).unwrap();
    secret.map(|secret| secret.reveal().to_owned())
}

fn text(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(body)
}

/// What is mounted later wins.
async fn answer(server: &MockServer, at: &str, answer: ResponseTemplate) {
    let count = server.received_requests().await.unwrap().len();
    let priority = u8::try_from(200 - count).unwrap();
    let mock = Mock::given(path(at)).respond_with(answer);
    mock.with_priority(priority).mount(server).await;
}

async fn a_reader(login: &str) -> MockServer {
    let server = MockServer::start().await;
    for (at, body) in [
        (LOGIN, login),
        ("/reader/api/0/token", "token"),
        (FEEDS, "feeds"),
    ] {
        let mock = Mock::given(path(at)).respond_with(text(body));
        mock.with_priority(250).mount(&server).await;
    }
    server
}

async fn count(server: &MockServer, at: &str) -> usize {
    let received = server.received_requests().await.unwrap();
    received.iter().filter(|sent| sent.url.path() == at).count()
}

/// Something that happens while the system asks the user whether a password may be stored.
struct Asking<'a> {
    secrets: &'a InMemory,
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send + 'a>>>,
}

impl<'a> Asking<'a> {
    fn new(secrets: &'a InMemory, meanwhile: impl FnOnce() + Send + 'a) -> Asking<'a> {
        Asking {
            secrets,
            meanwhile: Mutex::new(Some(Box::new(meanwhile))),
        }
    }

    fn ask(&self) {
        if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
            meanwhile();
        }
    }
}

impl Secrets for Asking<'_> {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.ask();
        self.secrets.set(id, secret)
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.ask();
        self.secrets.get(id)
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.secrets.delete(id)
    }
}

#[tokio::test]
async fn a_server_is_connected_with_one_login() {
    for (login, kind) in [(FRESHRSS, Kind::FreshRss), (MINIFLUX, Kind::Miniflux)] {
        let (app, reader) = (App::new(), a_reader(login).await);
        assert!(matches!(app.ask().await, Err(SyncError::NotConnected)));
        app.connect(&reader.uri(), PASSWORD).await.unwrap();
        let server = app.server().unwrap();
        assert_eq!((server.kind, server.stopped), (kind, None));
        assert_eq!((server.name.as_str(), server.is_home), ("alice", true));
        assert_eq!(app.password(&reader.uri()).as_deref(), Some(PASSWORD));
        app.assert_whole(&[&reader.uri()]);
        // The first sync needs no login of its own.
        assert_eq!(app.ask().await.unwrap(), "feeds");
        assert_eq!(count(&reader, LOGIN).await, 1);

        let app = app.restart();
        for _ in 0..2 {
            assert_eq!(app.ask().await.unwrap(), "feeds");
        }
        assert_eq!(count(&reader, LOGIN).await, 2);
    }
}

#[tokio::test]
async fn a_login_that_fails_stores_nothing_and_keeps_the_server_before() {
    let (app, reader, other) = (
        App::new(),
        a_reader(FRESHRSS).await,
        MockServer::start().await,
    );
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    for (response, error) in [
        (ResponseTemplate::new(401), ServerError::Refused),
        (text("SID=a\nLSID=b\nAuth=a"), ServerError::Unreadable),
        (text("<html>"), ServerError::Unreadable),
    ] {
        answer(&other, LOGIN, response).await;
        let tried = app.tried(&other.uri(), "wrong").await;
        assert_eq!(tried.err(), Some(error));
        assert_eq!(app.password(&other.uri()), None);
        assert_eq!(app.ask().await.unwrap(), "feeds");
        app.assert_whole(&[&reader.uri(), &other.uri()]);
    }
    // A mistyped password for the same server.
    answer(&reader, LOGIN, ResponseTemplate::new(401)).await;
    let tried = app.tried(&reader.uri(), "wrong").await;
    assert_eq!(tried.err(), Some(ServerError::Refused));
    assert_eq!(app.password(&reader.uri()).as_deref(), Some(PASSWORD));
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

#[tokio::test]
async fn disconnecting_deletes_the_password_and_the_notes() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let session = app.connections.open_to_choose(&*app.secrets).unwrap();
    app.learn();
    let before = count(&reader, FEEDS).await;
    app.connections.disconnect().unwrap();
    // Before the password is gone, which can take long.
    assert!(app.server().is_none());
    assert!(app.connections.status().unwrap().has_left_password);
    let late = session.ask(&feeds()).await;
    assert!(matches!(late, Err(SyncError::NotConnected)));
    assert!(matches!(app.ask().await, Err(SyncError::NotConnected)));
    assert_eq!(count(&reader, FEEDS).await, before);

    app.connections.clean_up(&*app.secrets).unwrap();
    app.assert_whole(&[&reader.uri()]);
    let rows = "SELECT (SELECT count(*) FROM server) + (SELECT count(*) FROM server_feed)
        + (SELECT count(*) FROM server_password)";
    assert_eq!(app.count(rows), 0);
    // Once more does nothing.
    app.connections.disconnect().unwrap();
    app.connections.clean_up(&*app.secrets).unwrap();
}

/// The server answers with this status only after the user has disconnected, or connected again.
async fn ask_meanwhile(status: u16, reconnects: bool) {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let session = app.connections.open_to_choose(&*app.secrets).unwrap();
    let late = ResponseTemplate::new(status).set_delay(Duration::from_millis(300));
    answer(&reader, FEEDS, late).await;
    let request = feeds();
    let meanwhile = async {
        while count(&reader, FEEDS).await == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        match reconnects {
            true => app.connect(&reader.uri(), "new").await.unwrap(),
            false => app.connections.disconnect().unwrap(),
        }
    };
    let (asked, ()) = tokio::join!(session.ask(&request), meanwhile);
    assert!(matches!(asked, Err(SyncError::NotConnected)), "{status}");
    assert_eq!(app.server().is_some(), reconnects);
    assert!(app.server().is_none_or(|server| server.stopped.is_none()));
}

/// Whatever it says, nobody may take it for news.
#[tokio::test]
async fn an_answer_after_disconnecting_is_no_success() {
    for reconnects in [false, true] {
        tokio::join!(
            ask_meanwhile(200, reconnects),
            ask_meanwhile(401, reconnects),
            ask_meanwhile(500, reconnects)
        );
    }
}

#[tokio::test]
async fn a_password_that_cannot_be_deleted_is_deleted_at_the_next_start() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    app.connections.disconnect().unwrap();
    app.secrets.fail(Some(SecretError::Denied));
    let failed = app.connections.clean_up(&*app.secrets);
    assert!(matches!(
        failed,
        Err(ConnectError::Secrets(SecretError::Denied))
    ));
    app.secrets.fail(None);
    assert!(app.password(&reader.uri()).is_some());
    let status = app.connections.status().unwrap();
    assert!(status.server.is_none() && status.has_left_password);
    app.restart().assert_whole(&[&reader.uri()]);
}

/// With the server before at the same address, or at another one.
#[tokio::test]
async fn a_password_that_cannot_be_stored_connects_nothing() {
    let (app, first, second) = (
        App::new(),
        a_reader(FRESHRSS).await,
        a_reader(FRESHRSS).await,
    );
    let all = [&*first.uri(), &*second.uri()];
    let fails = async |address: &str| {
        let tried = app.tried(address, "new").await.unwrap();
        app.secrets.fail(Some(SecretError::Unavailable));
        let kept = app.connections.keep(&*app.secrets, tried);
        app.secrets.fail(None);
        let error = SecretError::Unavailable;
        assert!(matches!(kept, Err(ConnectError::Secrets(e)) if e == error));
    };
    fails(all[0]).await;
    assert!(app.server().is_none());

    app.connect(all[0], PASSWORD).await.unwrap();
    fails(all[1]).await;
    assert_eq!(app.ask().await.unwrap(), "feeds");
    assert_eq!(app.password(all[0]).as_deref(), Some(PASSWORD));

    // The old one can be gone too, so the user has to enter it again.
    fails(all[0]).await;
    assert_eq!(app.server().unwrap().stopped, Some(Stop::NoPassword));
    assert!(matches!(app.ask().await, Err(SyncError::Stopped)));
    let app = app.restart();
    app.assert_whole(&all);
    app.connect(all[0], PASSWORD).await.unwrap();
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

#[tokio::test]
async fn without_a_password_nothing_is_asked() {
    for (error, stop) in [
        (None, Some(Stop::NoPassword)),
        (Some(SecretError::Denied), Some(Stop::NoAccess)),
        // Nothing was asked, so it may be tried again.
        (Some(SecretError::Unavailable), None),
    ] {
        let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
        app.connect(&reader.uri(), PASSWORD).await.unwrap();
        let mut app = app.restart();
        match error {
            None => app.secrets = Arc::default(),
            error => app.secrets.fail(error),
        }
        let before = reader.received_requests().await.unwrap().len();
        assert!(app.ask().await.is_err());
        assert_eq!(app.server().unwrap().stopped, stop);
        // It works again, but macOS asks nothing by itself.
        app.secrets.fail(None);
        if stop.is_some() {
            let app = app.restart();
            assert!(matches!(app.ask().await, Err(SyncError::Stopped)));
            assert_eq!(reader.received_requests().await.unwrap().len(), before);
        }
    }
}

#[tokio::test]
async fn a_refusal_outlives_a_restart() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let app = app.restart();
    answer(&reader, LOGIN, ResponseTemplate::new(401)).await;
    let refused = app.ask().await;
    assert!(matches!(
        refused,
        Err(SyncError::Server(ServerError::Refused))
    ));
    let mut app = app;
    for _ in 0..2 {
        assert!(matches!(app.ask().await, Err(SyncError::Stopped)));
        assert_eq!(app.server().unwrap().stopped, Some(Stop::Refused));
        app = app.restart();
    }
    assert_eq!(count(&reader, LOGIN).await, 2);
    app.assert_whole(&[&reader.uri()]);

    // The user enters the new one.
    answer(&reader, LOGIN, text(FRESHRSS)).await;
    app.connect(&reader.uri(), "new").await.unwrap();
    assert_eq!(app.ask().await.unwrap(), "feeds");
    assert_eq!(app.password(&reader.uri()).as_deref(), Some("new"));
}

/// A sync that began before the user entered the new password hears its refusal only now.
#[tokio::test]
async fn a_late_refusal_does_not_stop_the_new_login() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), "old").await.unwrap();
    let old = app.server().unwrap().id;
    app.connect(&reader.uri(), "new").await.unwrap();
    app.store.stop_server(old, Stop::Refused).unwrap();
    app.store.note_other_kind(old, Kind::Miniflux).unwrap();
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

#[tokio::test]
async fn each_sync_may_log_in_once() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let app = app.restart();
    answer(&reader, LOGIN, ResponseTemplate::new(503)).await;
    let session = app.connections.open_to_choose(&*app.secrets).unwrap();
    for syncs in 1..=2 {
        session.start_sync().await;
        for _ in 0..3 {
            assert!(session.ask(&feeds()).await.is_err());
        }
        assert_eq!(count(&reader, LOGIN).await, 1 + syncs);
    }
    assert_eq!(app.server().unwrap().stopped, None);
}

#[tokio::test]
async fn another_kind_stops_the_sync() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    app.learn();
    let app = app.restart();
    answer(&reader, LOGIN, text(MINIFLUX)).await;
    let other = app.ask().await;
    let error = ServerError::OtherKind(Kind::Miniflux);
    assert!(matches!(other, Err(SyncError::Server(e)) if e == error));
    assert_eq!(count(&reader, FEEDS).await, 0);
    let app = app.restart();
    let stopped = async |app: &App| {
        let server = app.server().unwrap();
        assert_eq!(server.kind, Kind::FreshRss);
        assert_eq!(server.new_kind, Some(Kind::Miniflux));
        assert!(matches!(app.ask().await, Err(SyncError::Stopped)));
        // They are forgotten only after the user chooses.
        assert_eq!(app.known(), 1);
    };
    stopped(&app).await;
    // A new password is no choice.
    app.connect(&reader.uri(), "new").await.unwrap();
    stopped(&app).await;
    // The old program is back.
    answer(&reader, LOGIN, text(FRESHRSS)).await;
    app.connect(&reader.uri(), "new").await.unwrap();
    assert_eq!(app.server().unwrap().new_kind, None);
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

/// What is known belongs to one server and one user there.
#[tokio::test]
async fn only_the_same_server_keeps_what_is_known() {
    let (app, reader, other) = (
        App::new(),
        a_reader(FRESHRSS).await,
        a_reader(FRESHRSS).await,
    );
    let with_slash = with_slash_of(&reader.uri());
    app.connect(&reader.uri(), "one").await.unwrap();
    app.learn();
    app.connect(&with_slash, "two").await.unwrap();
    assert_eq!(app.known(), 1);
    assert_eq!(app.password(&reader.uri()).as_deref(), Some("two"));

    app.connect(&other.uri(), PASSWORD).await.unwrap();
    assert_eq!(app.known(), 0);
    assert_eq!(app.address(), Some(with_slash_of(&other.uri())));
    app.assert_whole(&[&reader.uri(), &other.uri()]);

    app.learn();
    let password = Secret::new(PASSWORD).unwrap();
    let address = server_address(&other.uri()).unwrap();
    let bob = NewLogin::new(address, " bob ", password, true).unwrap();
    let tried = app.connections.try_login(bob).await.unwrap();
    app.connections.keep(&*app.secrets, tried).unwrap();
    assert_eq!(app.server().unwrap().name, "bob");
    assert_eq!(app.known(), 0);
    assert_eq!(app.password(&other.uri()), None, "that of alice");
}

fn with_slash_of(address: &str) -> String {
    format!("{address}/")
}

#[tokio::test]
async fn the_last_of_two_logins_counts() {
    let (app, first, second) = (
        App::new(),
        a_reader(FRESHRSS).await,
        a_reader(MINIFLUX).await,
    );
    let all = [&*first.uri(), &*second.uri()];
    // Both wait for the store of the system, in either order.
    for is_in_order in [true, false] {
        let one = app.tried(all[0], "one").await.unwrap();
        let two = app.tried(all[1], "two").await.unwrap();
        let mut both = [(one, false), (two, true)];
        if !is_in_order {
            both.reverse();
        }
        for (tried, counts) in both {
            let kept = app.connections.keep(&*app.secrets, tried);
            assert_eq!(kept.is_ok(), counts);
        }
        assert_eq!(app.address(), Some(with_slash_of(all[1])));
        app.assert_whole(&all);
    }
    // The second begins while the system still asks about the first.
    let one = app.tried(all[0], "one").await.unwrap();
    let connections = app.connections.clone();
    let two = login(all[1], "two").unwrap();
    let mut two = Box::pin(async move { connections.try_login(two).await });
    let asking = Asking::new(&app.secrets, || {
        let mut context = Context::from_waker(Waker::noop());
        assert!(two.as_mut().poll(&mut context).is_pending());
    });
    let kept = app.connections.keep(&asking, one);
    assert!(matches!(kept, Err(ConnectError::Superseded)));
    app.assert_whole(&[all[0]]);
}

/// The new password for the server works and is stored, but meanwhile the user tried another server, and
/// that one failed.
#[tokio::test]
async fn a_stored_password_is_used_when_another_login_came_between() {
    let (app, reader, other) = (
        App::new(),
        a_reader(FRESHRSS).await,
        a_reader(FRESHRSS).await,
    );
    app.connect(&reader.uri(), "old").await.unwrap();
    let old = app.connections.open_to_choose(&*app.secrets).unwrap();
    app.learn();
    let tried = app.tried(&reader.uri(), "new").await.unwrap();
    let connections = app.connections.clone();
    let mut second = Box::pin({
        let login = login(&other.uri(), "wrong").unwrap();
        async move { connections.try_login(login).await }
    });
    let asking = Asking::new(&app.secrets, || {
        let mut context = Context::from_waker(Waker::noop());
        assert!(second.as_mut().poll(&mut context).is_pending());
    });
    let kept = app.connections.keep(&asking, tried);
    assert!(matches!(kept, Err(ConnectError::Superseded)));
    drop(asking);
    drop(second);
    assert_eq!(app.password(&reader.uri()).as_deref(), Some("new"));
    assert_eq!(app.server().unwrap().stopped, None);
    assert_eq!(app.known(), 1);
    // What still has the old password ends.
    assert!(matches!(
        old.ask(&feeds()).await,
        Err(SyncError::NotConnected)
    ));
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

/// Whatever ends the app while the system asks, the password is found again.
#[tokio::test]
async fn a_password_is_noted_before_it_is_stored() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    for is_connected in [false, true] {
        let tried = app.tried(&reader.uri(), PASSWORD).await.unwrap();
        let asking = Asking::new(&app.secrets, || {
            assert_eq!(app.count("SELECT count(*) FROM server_password"), 1);
            let stopped = app.server().map(|server| server.stopped);
            assert_eq!(stopped, is_connected.then_some(Some(Stop::NoPassword)));
        });
        app.connections.keep(&asking, tried).unwrap();
        assert_eq!(app.server().unwrap().stopped, None);
    }
}

/// It counts as none, so its password is a left one.
#[tokio::test]
async fn a_damaged_server_leaves_no_password() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let damage = "UPDATE server SET kind = 'junk'";
    app.sql().execute_batch(damage).unwrap();
    assert!(app.server().is_none());
    assert!(app.connections.status().unwrap().has_left_password);
    app.restart().assert_whole(&[&reader.uri()]);
}

#[tokio::test]
async fn disconnecting_while_connecting_leaves_nothing() {
    let (app, reader) = (App::new(), a_reader(FRESHRSS).await);
    // After the login.
    let tried = app.tried(&reader.uri(), PASSWORD).await.unwrap();
    app.connections.disconnect().unwrap();
    let kept = app.connections.keep(&*app.secrets, tried);
    assert!(matches!(kept, Err(ConnectError::Superseded)));
    app.assert_whole(&[&reader.uri()]);

    // While the system asks, for a new server and for a new password.
    for is_connected in [false, true] {
        if is_connected {
            app.connect(&reader.uri(), "old").await.unwrap();
        }
        let tried = app.tried(&reader.uri(), PASSWORD).await.unwrap();
        let asking = Asking::new(&app.secrets, || app.connections.disconnect().unwrap());
        let kept = app.connections.keep(&asking, tried);
        assert!(matches!(kept, Err(ConnectError::Superseded)));
        assert!(app.server().is_none());
        app.assert_whole(&[&reader.uri()]);
    }

    // While the system asks whether a sync may read it.
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    let app = app.restart();
    let asking = Asking::new(&app.secrets, || app.connections.disconnect().unwrap());
    let opened = app.connections.open_to_choose(&asking);
    assert!(matches!(opened, Err(SyncError::NotConnected)));
    app.connections.clean_up(&*app.secrets).unwrap();
    app.assert_whole(&[&reader.uri()]);
}

/// The app ends at each step of storing: before the password is stored, after it, and after the server is
/// connected but the old password is still there.
#[tokio::test]
async fn an_app_that_ends_in_the_middle_leaves_no_half() {
    let (first, second) = (a_reader(FRESHRSS).await, a_reader(FRESHRSS).await);
    let all = [&*first.uri(), &*second.uri()];
    for old in [None, Some(all[0]), Some(all[1])] {
        for is_stored in [false, true] {
            let app = App::new();
            if let Some(old) = old {
                app.connect(old, "old").await.unwrap();
            }
            let address = server_address(all[1]).unwrap();
            app.store.expect_password(&address, "alice").unwrap();
            let id = SecretId::new(SecretKind::SyncServer, format!("{address} alice")).unwrap();
            // Replacing deletes first.
            app.secrets.delete(&id).unwrap();
            if is_stored {
                app.secrets.set(&id, &Secret::new("new").unwrap()).unwrap();
            }
            let app = app.restart();
            app.assert_whole(&all);
            let stopped = app.server().map(|server| server.stopped);
            let expected = old.map(|old| (old == all[1]).then_some(Stop::NoPassword));
            assert_eq!(stopped, expected);
        }
    }

    let app = App::new();
    app.connect(all[0], "old").await.unwrap();
    let tried = app.tried(all[1], "new").await.unwrap();
    struct NoDelete<'a>(&'a InMemory);
    impl Secrets for NoDelete<'_> {
        fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
            self.0.set(id, secret)
        }
        fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
            self.0.get(id)
        }
        fn delete(&self, _: &SecretId) -> Result<(), SecretError> {
            Err(SecretError::Denied)
        }
    }
    app.connections
        .keep(&NoDelete(&app.secrets), tried)
        .unwrap();
    assert_eq!(app.password(all[0]).as_deref(), Some("old"));
    assert!(app.connections.status().unwrap().has_left_password);
    let app = app.restart();
    app.assert_whole(&all);
    assert_eq!(app.ask().await.unwrap(), "feeds");
}

#[tokio::test]
async fn the_database_and_its_backups_have_no_password_or_token() {
    let (app, reader) = (App::new(), MockServer::start().await);
    let login = "SID=null/tok3n\nLSID=null\nAuth=alice/tok3n";
    for (at, body) in [
        (LOGIN, login),
        ("/reader/api/0/token", "alice/t0ken"),
        (FEEDS, "feeds"),
    ] {
        answer(&reader, at, text(body)).await;
    }
    app.connect(&reader.uri(), PASSWORD).await.unwrap();
    app.ask().await.unwrap();
    answer(&reader, LOGIN, ResponseTemplate::new(401)).await;
    let app = app.restart();
    app.ask().await.unwrap_err();
    // As a migration makes it.
    let backup = app.folder.join("test.db.v17.backup");
    let sql = "VACUUM INTO ?1";
    app.sql().execute(sql, [backup.to_str().unwrap()]).unwrap();
    let mut read = 0;
    let mut has_name = false;
    for file in fs::read_dir(&*app.folder).unwrap() {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        let has = |text: &str| {
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        };
        for secret in [PASSWORD, "tok3n", "t0ken"] {
            assert!(!has(secret), "{secret}");
        }
        has_name |= has("alice");
        read += 1;
    }
    assert!(read >= 2 && has_name);
}

#[test]
fn an_address_is_read_as_it_is_typed() {
    for (typed, address) in [
        (" https://Reader.example ", "https://reader.example/"),
        ("https://reader.example/rss//", "https://reader.example/rss"),
        ("https://reader.example/rss", "https://reader.example/rss"),
        ("https://reader.example:443/", "https://reader.example/"),
        // Nobody takes it for the letters that it imitates.
        ("https://rеader.example/", "https://xn--rader-zwe.example/"),
    ] {
        assert_eq!(server_address(typed).unwrap().as_str(), address);
    }
    let long = format!("https://reader.example/{}", "a".repeat(500));
    for typed in ["", "reader.example", "mailto:a@b.example", "data:,a", &long] {
        assert_eq!(server_address(typed), Err(AddressError::BadAddress));
    }
}

#[test]
fn what_cannot_be_a_login_asks_nobody() {
    let new = |address: &str, name: &str, is_home| {
        let password = Secret::new(PASSWORD).unwrap();
        NewLogin::new(server_address(address)?, name, password, is_home).map(|_| ())
    };
    let good = "https://reader.example/";
    assert_eq!(new(good, "alice", false), Ok(()));
    for (address, error) in [
        ("https://alice:x@reader.example/", ServerError::BadAddress),
        ("https://reader.example/?a=b", ServerError::BadAddress),
        ("https://reader.example/#a", ServerError::BadAddress),
        ("ftp://reader.example/", ServerError::BadAddress),
        ("http://reader.example/", ServerError::NeedsHttps),
        ("https://192.168.0.1/", FetchError::BlockedAddress.into()),
    ] {
        assert_eq!(new(address, "alice", false), Err(error), "{address}");
    }
    let public = new("http://203.0.113.7/", "alice", true);
    assert_eq!(public, Err(FetchError::BlockedAddress.into()));
    let long = "a".repeat(2_000);
    for name in ["", " ", "a\nb", "a\0", &long] {
        assert_eq!(new(good, name, false), Err(ServerError::Refused));
    }
}

#[test]
fn a_better_address_is_suggested() {
    let missing = ServerError::Status {
        status: 404,
        retry_after: None,
    };
    let better = |address: &str, error: &ServerError| {
        better_address(&server_address(address).unwrap(), error).map(String::from)
    };
    let freshrss = "https://a.example/rss/api/greader.php";
    for site in ["https://a.example/rss", "https://a.example/rss/"] {
        assert_eq!(better(site, &missing).as_deref(), Some(freshrss));
    }
    assert_eq!(better(freshrss, &missing), None);
    let place = "https://nas.local/rss";
    let moved = ServerError::Moved(Some(place.parse().unwrap()));
    assert_eq!(
        better("http://nas.local/rss", &moved).as_deref(),
        Some(place)
    );
    for error in [ServerError::Moved(None), ServerError::Refused] {
        assert_eq!(better("http://nas.local/rss", &error), None);
    }
}

/// The migration can never change, so this plays through what the next tasks write.
#[test]
fn the_tables_hold_what_the_feeds_need() {
    let app = App::new();
    let url = |at: &str| format!("https://{at}.example/feed").parse().unwrap();
    let ours = ["a", "b"].map(|at| app.store.add_feed(&url(at), at, None).unwrap());
    let sql = app.sql();
    sql.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    let add = |there: Option<&str>, feed: Option<usize>, state: &str| {
        let feed = feed.map(|feed| ours[feed].as_bytes().to_vec());
        let row = "INSERT INTO server_feed (there_id, feed_id, state) VALUES (?1, ?2, ?3)";
        sql.execute(row, rusqlite::params![there, feed, state])
    };
    // Two of theirs can be one of ours, and many wait that are none of ours.
    for (there, feed) in [("feed/1", Some(0)), ("feed/2", Some(0)), ("feed/3", None)] {
        add(Some(there), feed, "there").unwrap();
    }
    add(None, Some(1), "sending").unwrap();
    // An ID names one feed there.
    assert!(add(Some("feed/1"), Some(1), "there").is_err());
    // A server was restored: both that are one of ours are gone, and an ID comes again for another address.
    let gone = "UPDATE server_feed SET there_id = NULL, state = 'gone' WHERE state = 'there'";
    sql.execute_batch(gone).unwrap();
    add(Some("feed/1"), None, "there").unwrap();
    add(Some("feed/2"), Some(0), "there").unwrap();
    // One that was removed here does not come back, whatever becomes of our feed.
    sql.execute_batch("UPDATE server_feed SET state = 'left' WHERE there_id = 'feed/2'")
        .unwrap();
    app.store.remove_feed(ours[0]).unwrap();
    sql.execute_batch(
        "DELETE FROM feed_owner; DELETE FROM subscription; DELETE FROM folder_feed; DELETE FROM feed",
    )
    .unwrap();
    let left = "SELECT count(*) FROM server_feed WHERE there_id = 'feed/2' AND state = 'left'";
    assert_eq!(app.count(left), 1);
}

/// The same server with `https` keeps what is known, and nothing else that looks like it does.
#[test]
fn a_move_to_https_keeps_what_is_known() {
    for (old, new, is_same) in [
        ("http://nas.local/rss", "https://nas.local/rss", true),
        (
            "http://nas.local:8080/rss",
            "https://nas.local:8080/rss",
            true,
        ),
        ("http://nas.local:8080/rss", "https://nas.local/rss", true),
        ("https://nas.local/rss", "http://nas.local/rss", false),
        ("http://nas.local/rss", "https://nas.local/", false),
        ("http://nas.local/rss", "https://nas.local:8443/rss", false),
        ("http://nas.local/rss", "https://nas.example/rss", false),
    ] {
        let app = App::new();
        let connect = |address: &str| {
            let new = NewServer {
                id: uuid::Uuid::now_v7(),
                kind: Kind::FreshRss,
                address: &server_address(address).unwrap(),
                name: "alice",
                is_home: true,
            };
            app.store.connect_server(&new).unwrap();
        };
        connect(old);
        app.learn();
        connect(new);
        assert_eq!(app.address().as_deref(), Some(new));
        let known = app.known();
        assert_eq!(known == 1, is_same, "{old} {new}");
    }
}
