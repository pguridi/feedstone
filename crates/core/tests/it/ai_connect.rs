//! Connecting an AI with a key, with secrets in memory and servers on this computer.

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feedstone_core::ai::connect::{
    ConnectError, Connections, NewConnection, NoList, Tried, better_address, is_suggested,
};
use feedstone_core::ai::gate::{Clock, Gate, No, Why};
use feedstone_core::fetch::{AddressError, FetchError, Reach, server_address};
use feedstone_core::secrets::{InMemory, Secret, SecretError, SecretId, SecretKind, Secrets};
use feedstone_core::store::ai::{
    AiConnection, AiLimit, ChoiceState, ConnectionState, JobKind, ModelChoice, Moment, PaidBy,
    Provider,
};
use feedstone_core::store::{Store, StoreError};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::{Agreed, TestFolder, TestStore, is_not_allowed, item, url};

const KEY: &str = "sk-made-up-first";
const OTHER: &str = "sk-made-up-second";
const START: &str = "2026-12-29T12:00:00Z";

/// A clock in UTC that a test moves.
#[derive(Clone)]
struct Hand(Arc<Mutex<Timestamp>>);

impl Clock for Hand {
    fn moment(&self) -> Moment {
        let now = *self.0.lock().unwrap();
        let today = now.to_string()[..10].parse().unwrap();
        Moment { now, today }
    }

    fn start_of(&self, day: Date) -> Timestamp {
        format!("{day}T00:00:00Z").parse().unwrap()
    }
}

struct App {
    // Before the folder, because Windows removes no open file.
    connections: Arc<Connections>,
    gate: Arc<Gate>,
    store: Arc<Store>,
    secrets: Arc<InMemory>,
    clock: Hand,
    folder: TestFolder,
}

impl App {
    fn new() -> App {
        let TestStore { store, folder } = TestStore::new();
        let clock = Hand(Arc::new(Mutex::new(START.parse().unwrap())));
        App::on(store, folder, Arc::default(), clock)
    }

    fn on(store: Store, folder: TestFolder, secrets: Arc<InMemory>, clock: Hand) -> App {
        let store = Arc::new(store);
        let gate = Arc::new(Gate::new(store.clone(), Box::new(clock.clone())));
        App {
            connections: Arc::new(Connections::new(store.clone(), gate.clone())),
            gate,
            store,
            secrets,
            clock,
            folder,
        }
    }

    /// Ends the app without a word, as a crash does, and starts it again.
    fn restart(self) -> App {
        let App {
            folder,
            secrets,
            clock,
            ..
        } = self;
        let store = Store::open(&folder.join("test.db")).unwrap();
        let app = App::on(store, folder, secrets, clock);
        app.connections.clean_up(&*app.secrets).unwrap();
        app
    }

    async fn tried(&self, address: &str, key: Option<&str>) -> Result<Tried, ConnectError> {
        self.connections.try_out(own(address, key, None)?).await
    }

    async fn connect(&self, address: &str, key: Option<&str>) -> Result<Uuid, ConnectError> {
        let tried = self.tried(address, key).await?;
        self.connections.keep(&*self.secrets, tried)?;
        Ok(self.at(address, key.is_some()).unwrap().id)
    }

    fn all(&self) -> Vec<AiConnection> {
        self.store.ai_connections(self.clock.moment().now).unwrap()
    }

    fn at(&self, address: &str, has_key: bool) -> Option<AiConnection> {
        let address = server_address(address).unwrap();
        let place = NewConnection::own(address, false, None, None).unwrap();
        let paid_by = if has_key {
            PaidBy::Key
        } else {
            PaidBy::Nothing
        };
        self.all()
            .into_iter()
            .find(|one| one.paid_by == paid_by && one.address == *place.address())
    }

    fn state(&self, id: Uuid) -> ConnectionState {
        self.all().iter().find(|one| one.id == id).unwrap().state
    }

    fn key(&self, address: &str) -> Option<String> {
        let secret = self.secrets.get(&secret_at(address)).unwrap();
        secret.map(|secret| secret.reveal().to_owned())
    }

    /// The rule that holds whenever nothing runs: each key belongs to a connection, and a connection that seems fine
    /// has its key.
    fn assert_whole(&self, addresses: &[&str]) {
        for address in addresses {
            let state = self.at(address, true).map(|one| one.state);
            let is_known = state.is_some_and(|state| state != ConnectionState::Disconnected);
            let has_key = self.key(address).is_some();
            assert!(is_known || !has_key, "{address}: a left key");
            let seems_fine = state == Some(ConnectionState::Connected);
            assert!(!seems_fine || has_key, "{address}: no key");
        }
        assert!(!self.connections.has_left_key().unwrap());
    }

    fn limit(&self, id: Uuid) {
        self.store.set_ai_token_limit(id, Some(1_000_000)).unwrap();
    }

    /// Lets this model do the labels by itself.
    fn choose(&self, id: Uuid, model: &str) {
        let model = ModelChoice::Named(model.into());
        self.store.pick_ai(JobKind::Labels, id, &model).unwrap();
        self.store.set_ai_automatic(JobKind::Labels, true).unwrap();
    }
}

fn own(address: &str, key: Option<&str>, old: Option<Uuid>) -> Result<NewConnection, ConnectError> {
    let key = key.map(|key| Secret::new(key).unwrap());
    NewConnection::own(server_address(address)?, false, key, old)
}

fn secret_at(address: &str) -> SecretId {
    let address = server_address(address).unwrap();
    let address = address.as_str().trim_end_matches('/');
    SecretId::new(SecretKind::Ai, format!("own {address} key")).unwrap()
}

fn list_of(names: &[&str]) -> ResponseTemplate {
    let models: Vec<_> = names.iter().map(|name| json!({"id": name})).collect();
    ResponseTemplate::new(200).set_body_json(json!({"object": "list", "data": models}))
}

fn says(answer: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "id": "made-up",
        "object": "chat.completion",
        "model": "a",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": answer},
            "finish_reason": "stop",
        }],
        "usage": {"prompt_tokens": 60, "completion_tokens": 9, "total_tokens": 69},
    }))
}

/// What is mounted later wins.
async fn answer(server: &MockServer, at: &str, answer: ResponseTemplate) {
    let count = server.received_requests().await.unwrap().len();
    let priority = u8::try_from(200 - count).unwrap();
    let mock = Mock::given(path(at)).respond_with(answer);
    mock.with_priority(priority).mount(server).await;
}

/// An AI that has the models "a" and "b", and passes the test.
async fn an_ai() -> MockServer {
    // One of its own, so that it is off when it is dropped.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = MockServer::builder().listener(listener).start().await;
    let list = Mock::given(method("GET")).and(path("/v1/models"));
    list.respond_with(list_of(&["a", "b"]))
        .with_priority(250)
        .mount(&server)
        .await;
    let ask = Mock::given(method("POST")).and(path("/v1/chat/completions"));
    ask.respond_with(says(r#"{"color":"blue"}"#))
        .with_priority(250)
        .mount(&server)
        .await;
    server
}

fn v1(server: &MockServer) -> String {
    format!("{}/v1", server.uri())
}

async fn keys_heard(server: &MockServer) -> Vec<Option<String>> {
    let requests = server.received_requests().await.unwrap();
    let key = |one: &wiremock::Request| {
        let value = one.headers.get("authorization")?;
        Some(value.to_str().unwrap().to_owned())
    };
    requests.iter().map(key).collect()
}

/// While the system asks the user about a secret, something else happens.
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
}

impl Secrets for Asking<'_> {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        let result = self.secrets.set(id, secret);
        let meanwhile = self.meanwhile.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        result
    }
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        self.secrets.get(id)
    }
    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.secrets.delete(id)
    }
}

// ---- Connecting

#[tokio::test]
async fn an_ai_is_connected_with_its_key() {
    let (app, server) = (App::new(), an_ai().await);
    let news = app.gate.ended_waits();
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    assert!(news.has_changed().unwrap(), "who waits hears of it");
    assert_eq!(app.key(&address).as_deref(), Some(KEY));
    let names = |id| {
        let models = app.store.ai_models(id).unwrap();
        models.into_iter().map(|one| one.id).collect::<Vec<_>>()
    };
    assert_eq!(names(id), ["a", "b"]);
    assert_eq!(app.at(&address, true).unwrap().reach, Reach::ThisComputer);
    app.connections.test(id, "a", None).await.unwrap();
    let expected = Some(format!("Bearer {KEY}"));
    assert_eq!(keys_heard(&server).await, [expected.clone(), expected]);

    // One without a key is another connection, and asks no store.
    app.secrets.fail(Some(SecretError::Denied));
    let bare = app.connect(&address, None).await.unwrap();
    app.connections.test(bare, "a", None).await.unwrap();
    assert_eq!(keys_heard(&server).await[2..], [None, None]);
    app.secrets.fail(None);
    app.assert_whole(&[&address]);
    let app = app.restart();
    assert!(app.connections.is_open(bare).unwrap());
    assert!(!app.connections.is_open(id).unwrap());
    app.connections.open(&*app.secrets, id).unwrap();
    app.connections.test(id, "a", None).await.unwrap();
}

#[tokio::test]
async fn an_ai_that_does_not_answer_is_not_connected() {
    let app = App::new();
    let server = an_ai().await;
    let address = v1(&server);
    let html = ResponseTemplate::new(200).set_body_string("<html>");
    let unknown = ResponseTemplate::new(200).set_body_json(json!({"data": [{"name": 1}]}));
    let moved = ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:1/");
    for (reply, expected) in [
        (ResponseTemplate::new(401), NoList::Refused(Why::KeyRefused)),
        (ResponseTemplate::new(404), NoList::NotFound),
        (ResponseTemplate::new(503), NoList::Refused(Why::Down)),
        (html, NoList::Unreadable),
        (unknown, NoList::Unreadable),
        (moved, NoList::Moved),
    ] {
        answer(&server, "/v1/models", reply).await;
        let error = app.connect(&address, Some(KEY)).await.unwrap_err();
        let ConnectError::List(why) = error else {
            panic!("{error:?}");
        };
        assert_eq!(why, expected);
        assert!(!format!("{error:?} {error}").contains(KEY));
    }
    assert!(app.all().is_empty());
    app.assert_whole(&[&address]);
}

#[test]
fn an_address_that_could_hold_a_secret_asks_nobody() {
    for address in [
        "https://me:pw@ai.example/v1",
        "https://ai.example/v1?key=1",
        "https://ai.example/v1#key",
        "http://ai.example/v1",
        "http://169.254.169.254/v1",
    ] {
        let result = own(address, Some(KEY), None);
        assert!(matches!(result, Err(ConnectError::Address(_))), "{address}");
    }
    let bad = own("https://ai.example/v1", Some("sk\nx"), None);
    assert!(matches!(bad, Err(ConnectError::BadKey)));
    // Our addresses are fixed.
    let key = || Secret::new(KEY).unwrap();
    for (provider, address) in [
        (Provider::OpenAi, "https://api.openai.com/v1"),
        (Provider::Anthropic, "https://api.anthropic.com/v1"),
        (Provider::OpenRouter, "https://openrouter.ai/api/v1"),
    ] {
        let known = NewConnection::known(provider, key()).unwrap();
        assert_eq!(known.address(), &url(address));
        assert_eq!(known.reach(), Reach::Public);
    }
    assert!(NewConnection::known(Provider::Own, key()).is_err());
}

/// What goes to this computer needs no permission of the user, so nothing else may pass for it.
#[test]
fn only_this_computer_counts_as_this_computer() {
    for (address, is_home, expected) in [
        ("http://localhost:11434/v1", false, Reach::ThisComputer),
        ("http://ai.localhost./v1", false, Reach::ThisComputer),
        ("http://127.0.0.1:1/v1", true, Reach::ThisComputer),
        ("http://[::1]:1/v1", true, Reach::ThisComputer),
        ("http://nas.local/v1", true, Reach::Home),
        ("https://localhost.example/v1", false, Reach::Public),
        ("https://127.0.0.1.example/v1", false, Reach::Public),
        ("https://notlocalhost/v1", true, Reach::Home),
        ("http://192.168.1.2/v1", true, Reach::Home),
        ("https://203.0.113.9/v1", false, Reach::Public),
    ] {
        assert_eq!(Reach::of(&url(address), is_home), expected, "{address}");
    }
}

#[test]
fn a_better_address_is_only_suggested_below_an_own_one() {
    let not_found = ConnectError::List(NoList::NotFound);
    let better = |address| better_address(&server_address(address).unwrap(), &not_found);
    assert_eq!(
        better("http://nas.local:1"),
        Some(url("http://nas.local:1/v1"))
    );
    let below = better("https://ai.example/llm/");
    assert_eq!(below, Some(url("https://ai.example/llm/v1")));
    assert_eq!(better("https://ai.example/v1/"), None);
    let other = ConnectError::List(NoList::Fetch(FetchError::Network));
    assert_eq!(better_address(&url("http://nas.local/"), &other), None);
}

#[test]
fn a_model_is_suggested_only_where_we_know_the_provider() {
    assert!(is_suggested(Provider::OpenAi, "gpt-6-luna"));
    assert!(!is_suggested(Provider::OpenAi, "gpt-6-luna:batch"));
    assert!(!is_suggested(Provider::Own, "gpt-6-luna"));
}

// ---- The key

#[tokio::test]
async fn a_key_that_was_not_stored_makes_no_connection() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let refused = |result: Result<Uuid, ConnectError>| {
        let is_refused = matches!(result, Err(ConnectError::Secrets(SecretError::Denied)));
        assert!(is_refused, "{result:?}");
    };
    app.secrets.fail(Some(SecretError::Denied));
    refused(app.connect(&address, Some(KEY)).await);
    assert_eq!(
        app.at(&address, true).unwrap().state,
        ConnectionState::Disconnected
    );
    // It could have been stored in spite of the error.
    assert!(app.connections.has_left_key().unwrap());
    app.secrets.fail(None);
    app.connections.clean_up(&*app.secrets).unwrap();
    app.assert_whole(&[&address]);

    // One that was connected loses its key, and does not go on with the one in memory.
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    app.choose(id, "a");
    app.secrets.fail(Some(SecretError::Denied));
    refused(app.connect(&address, Some(OTHER)).await);
    app.secrets.fail(None);
    assert_eq!(app.state(id), ConnectionState::NoKey);
    let asked = app.connections.test(id, "a", None).await;
    assert_eq!(asked, Err(No::NeedsUser(Why::NoKey)));
    let opened = app.connections.open(&*app.secrets, id);
    assert!(matches!(opened, Err(ConnectError::NoKey)));
    let choice = app.store.ai_choice(JobKind::Labels).unwrap().unwrap();
    assert!(!choice.automatic, "the next key can be of another account");
    app.assert_whole(&[&address]);
}

#[tokio::test]
async fn a_refused_keychain_waits_for_the_user() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    let app = app.restart();
    // One that cannot be reached is no refusal.
    app.secrets.fail(Some(SecretError::Unavailable));
    assert!(app.connections.open(&*app.secrets, id).is_err());
    assert_eq!(app.state(id), ConnectionState::Connected);
    app.secrets.fail(Some(SecretError::Denied));
    assert!(app.connections.open(&*app.secrets, id).is_err());
    let app = app.restart_without_cleaning();
    assert_eq!(app.state(id), ConnectionState::KeyLocked);
    let asked = app.connections.test(id, "a", None).await;
    assert_eq!(asked, Err(No::NeedsUser(Why::KeyLocked)));
    app.secrets.fail(None);
    app.connections.open(&*app.secrets, id).unwrap();
    app.connections.try_again(id).unwrap();
    assert_eq!(app.state(id), ConnectionState::Connected);
    app.connections.test(id, "a", None).await.unwrap();
}

#[tokio::test]
async fn a_replaced_key_stops_requests_with_the_old_one() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    let old = app.all()[0].session();
    assert_eq!(app.connect(&address, Some(OTHER)).await.unwrap(), id);
    assert_eq!(app.key(&address).as_deref(), Some(OTHER));
    // Late news about the first one changes nothing.
    let refused = ConnectionState::KeyRefused;
    assert!(!app.store.set_ai_state(old, refused).unwrap());
    assert!(app.gate.set_key(old, Secret::new(KEY)).is_err());
    app.connections.test(id, "a", None).await.unwrap();
    let heard = keys_heard(&server).await;
    assert_eq!(
        heard.last().unwrap().as_deref(),
        Some(&*format!("Bearer {OTHER}"))
    );
}

#[tokio::test]
async fn another_address_erases_the_key() {
    let (app, first, second) = (App::new(), an_ai().await, an_ai().await);
    let (old, new) = (v1(&first), v1(&second));
    let id = app.connect(&old, Some(KEY)).await.unwrap();
    app.limit(id);
    // One that does not work changes nothing.
    answer(&second, "/v1/models", ResponseTemplate::new(401)).await;
    let replaces = || own(&new, Some(OTHER), Some(id)).unwrap();
    assert!(app.connections.try_out(replaces()).await.is_err());
    assert_eq!(app.key(&old).as_deref(), Some(KEY));
    assert_eq!(app.state(id), ConnectionState::Connected);

    answer(&second, "/v1/models", list_of(&["c"])).await;
    let tried = app.connections.try_out(replaces()).await.unwrap();
    app.connections.keep(&*app.secrets, tried).unwrap();
    assert_eq!(
        (app.key(&old), app.key(&new).as_deref()),
        (None, Some(OTHER))
    );
    assert_eq!(app.state(id), ConnectionState::Disconnected);
    app.assert_whole(&[&old, &new]);
    // The key of the first address never went to the second.
    let all = keys_heard(&second).await;
    assert!(all.iter().flatten().all(|key| !key.contains(KEY)));
}

#[tokio::test]
async fn disconnecting_stops_what_waits() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    app.choose(id, "a");
    let slow = says(r#"{"color":"blue"}"#).set_delay(Duration::from_millis(300));
    answer(&server, "/v1/chat/completions", slow).await;
    let ask = || {
        let connections = app.connections.clone();
        tokio::spawn(async move { connections.test(id, "a", None).await })
    };
    let (first, second) = (ask(), ask());
    while server.received_requests().await.unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    app.connections.disconnect(id).unwrap();
    let _ = first.await.unwrap();
    let second = second.await.unwrap();
    assert_eq!(second, Err(No::NeedsUser(Why::NotConnected)));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    // At once, also when the system does not let the key go.
    app.secrets.fail(Some(SecretError::Denied));
    assert!(app.connections.clean_up(&*app.secrets).is_err());
    assert_eq!(app.state(id), ConnectionState::Disconnected);
    assert!(app.connections.has_left_key().unwrap());
    let opened = app.connections.is_open(id);
    assert!(matches!(opened, Err(ConnectError::NotConnected)));
    app.secrets.fail(None);
    let app = app.restart();
    assert_eq!(app.key(&address), None);
    app.assert_whole(&[&address]);
}

/// The app ends at each step of storing: after the note, after the old key is gone, and after the new one is there.
#[tokio::test]
async fn an_app_that_ends_in_the_middle_leaves_no_half() {
    let server = an_ai().await;
    let address = v1(&server);
    let here = server_address(&address).unwrap();
    for was_connected in [false, true] {
        for step in 0..3 {
            let app = App::new();
            if was_connected {
                let id = app.connect(&address, Some(KEY)).await.unwrap();
                app.choose(id, "a");
            }
            let (provider, reach) = (Provider::Own, Reach::ThisComputer);
            app.store
                .expect_ai_key(provider, &here, PaidBy::Key, reach)
                .unwrap();
            if step > 0 {
                app.secrets.delete(&secret_at(&address)).unwrap();
            }
            if step > 1 {
                let key = Secret::new(OTHER).unwrap();
                app.secrets.set(&secret_at(&address), &key).unwrap();
            }
            let app = app.restart();
            app.assert_whole(&[&address]);
            let expected = match was_connected {
                true => ConnectionState::NoKey,
                false => ConnectionState::Disconnected,
            };
            let connection = app.at(&address, true).unwrap();
            assert_eq!(connection.state, expected);
            if was_connected {
                let choice = app.store.ai_choice(JobKind::Labels).unwrap().unwrap();
                assert!(!choice.automatic, "step {step}");
                let opened = app.connections.open(&*app.secrets, connection.id);
                assert_eq!(opened.is_ok(), step != 1);
            }
        }
    }
}

#[tokio::test]
async fn the_last_of_two_connects_counts() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let first = app.tried(&address, Some(KEY)).await.unwrap();
    let second = app.tried(&address, Some(OTHER)).await.unwrap();
    let result = app.connections.keep(&*app.secrets, first);
    assert!(matches!(result, Err(ConnectError::Superseded)));
    assert!(app.at(&address, true).is_none());
    app.connections.keep(&*app.secrets, second).unwrap();
    assert_eq!(app.key(&address).as_deref(), Some(OTHER));
    app.assert_whole(&[&address]);

    // Another place is no other try.
    let other = an_ai().await;
    let here = app.tried(&address, Some(KEY)).await.unwrap();
    app.connect(&v1(&other), Some(OTHER)).await.unwrap();
    app.connections.keep(&*app.secrets, here).unwrap();
    app.assert_whole(&[&address, &v1(&other)]);
}

#[tokio::test]
async fn disconnecting_while_connecting_leaves_nothing() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    let disconnect = || app.connections.disconnect(id).unwrap();
    // Before the key is stored, and while the system asks about it.
    let tried = app.tried(&address, Some(OTHER)).await.unwrap();
    disconnect();
    let before = app.connections.keep(&*app.secrets, tried);
    assert!(matches!(before, Err(ConnectError::Superseded)));
    app.connections.clean_up(&*app.secrets).unwrap();
    app.assert_whole(&[&address]);
    app.connect(&address, Some(KEY)).await.unwrap();
    let tried = app.tried(&address, Some(OTHER)).await.unwrap();
    let asking = Asking::new(&app.secrets, disconnect);
    let during = app.connections.keep(&asking, tried);
    assert!(matches!(during, Err(ConnectError::Superseded)));
    assert_eq!(app.key(&address), None);
    assert_eq!(app.state(id), ConnectionState::Disconnected);
    app.assert_whole(&[&address]);
}

#[tokio::test]
async fn the_database_has_no_key() {
    let (app, server) = (App::new(), an_ai().await);
    let address = v1(&server);
    let id = app.connect(&address, Some(KEY)).await.unwrap();
    app.connections.test(id, "a", None).await.unwrap();
    answer(&server, "/v1/models", ResponseTemplate::new(401)).await;
    assert!(app.connect(&address, Some(OTHER)).await.is_err());
    let mut seen = 0;
    for file in fs::read_dir(&*app.folder).unwrap() {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        for key in [KEY, OTHER] {
            let has_key = bytes.windows(key.len()).any(|part| part == key.as_bytes());
            assert!(!has_key);
        }
        seen += bytes.len();
    }
    assert!(seen > 0);
}

// ---- Models

#[tokio::test]
async fn the_test_sends_no_article() {
    let (app, server) = (App::new(), an_ai().await);
    let id = app.connect(&v1(&server), None).await.unwrap();
    let feed = app
        .store
        .add_feed(&url("https://a.example/feed"), "", None)
        .unwrap();
    app.store.save_item(item(feed, "secret-words")).unwrap();
    app.connections.test(id, "b", None).await.unwrap();
    let sent = server.received_requests().await.unwrap().pop().unwrap();
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body["model"], "b");
    let text = body.to_string();
    assert!(text.contains("The sky is blue."));
    assert!(!text.contains("secret-words") && !text.contains("a.example"));
    // It is in the ledger like any other.
    let used = app.store.ai_use(app.clock.moment()).unwrap();
    assert_eq!(used.len(), 1);
    assert_eq!(used[0].job, Some(JobKind::Test));
    // What an own server says of 69 tokens is too little.
    assert!(used[0].month.tokens > 69);
}

#[tokio::test]
async fn a_model_that_cannot_answer_fails_the_test() {
    let (app, server) = (App::new(), an_ai().await);
    let id = app.connect(&v1(&server), None).await.unwrap();
    let unknown = app.connections.test(id, "c", None).await;
    assert_eq!(unknown, Err(No::NeedsUser(Why::ModelGone)));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    let ask = "/v1/chat/completions";
    answer(&server, ask, says("The sky is blue.")).await;
    let words = app.connections.test(id, "a", None).await;
    assert_eq!(words, Err(No::Failed(Why::DoesNotFit)));
    answer(&server, ask, says(r#"{"color":"mauve"}"#)).await;
    assert!(app.connections.test(id, "a", None).await.is_err());
    // Another try can work, and no earlier answer is kept.
    answer(&server, ask, says(r#"{"color":"blue"}"#)).await;
    app.connections.test(id, "a", None).await.unwrap();
}

#[tokio::test]
async fn a_model_that_is_gone_stops_its_jobs() {
    let (app, server) = (App::new(), an_ai().await);
    let id = app.connect(&v1(&server), None).await.unwrap();
    app.choose(id, "a");
    let state = || app.store.ai_choice(JobKind::Labels).unwrap().unwrap().state;
    let later = || {
        *app.clock.0.lock().unwrap() += SignedDuration::from_hours(25);
    };
    let ask = async |reply| {
        later();
        answer(&server, "/v1/models", reply).await;
        app.connections.load_models(id).await
    };
    // What is no list says nothing about the models.
    for bad in [
        ResponseTemplate::new(500),
        ResponseTemplate::new(200).set_body_string("<html>"),
        ResponseTemplate::new(200).set_body_json(json!({"data": [{"title": "a"}]})),
    ] {
        assert!(ask(bad).await.is_err());
        assert_eq!(state(), ChoiceState::Ready);
        assert_eq!(app.store.ai_models(id).unwrap().len(), 2);
    }
    ask(list_of(&["b"])).await.unwrap();
    assert_eq!(state(), ChoiceState::ModelGone);
    assert!(
        app.store.ai_model(id, "a").unwrap().is_some(),
        "for what is on its way"
    );

    // It is looked for once a day, and then its jobs go on.
    let lists = async || server.received_requests().await.unwrap().len();
    answer(&server, "/v1/models", list_of(&["a"])).await;
    let before = lists().await;
    app.connections.look_for_gone_models().await.unwrap();
    assert_eq!((lists().await, state()), (before, ChoiceState::ModelGone));
    later();
    app.connections.look_for_gone_models().await.unwrap();
    assert_eq!((lists().await, state()), (before + 1, ChoiceState::Ready));
    later();
    app.connections.look_for_gone_models().await.unwrap();
    assert_eq!(lists().await, before + 1, "nobody misses one");
}

#[tokio::test]
async fn a_list_is_not_asked_without_pause() {
    let (app, server) = (App::new(), an_ai().await);
    let id = app.connect(&v1(&server), None).await.unwrap();
    for _ in 0..5 {
        app.connections.load_models(id).await.unwrap();
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    // Connecting again asks anew, and forgets what was said before.
    app.connect(&v1(&server), None).await.unwrap();
    app.connections.load_models(id).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn a_local_server_that_is_off_is_asked_later() {
    let app = App::new();
    let server = an_ai().await;
    let address = v1(&server);
    let id = app.connect(&address, None).await.unwrap();
    app.choose(id, "a");
    drop(server);
    let asked = app.connections.test(id, "a", None).await;
    assert_eq!(asked, Err(No::Failed(Why::Down)));
    assert!(app.connections.load_models(id).await.is_err());
    // The choice stays, and nothing waits for the user.
    let choice = app.store.ai_choice(JobKind::Labels).unwrap().unwrap();
    assert_eq!(choice.state, ChoiceState::Ready);
    assert!(choice.automatic);
    assert_eq!(app.state(id), ConnectionState::Connected);
}

// ---- What the user agreed to

/// The question was about what the user saw, and nothing else.
#[tokio::test]
async fn a_yes_counts_only_for_what_was_asked() {
    let (app, server) = (App::new(), an_ai().await);
    let store = &app.store;
    let id = app.connect(&v1(&server), None).await.unwrap();
    let session = || app.all()[0].session();
    let job = JobKind::Labels;
    let named = |name: &str| ModelChoice::Named(name.into());
    assert!(store.choose_ai(job, None, session(), &named("a")).unwrap());
    let seen = store.ai_choice(job).unwrap().unwrap();
    // Another model since.
    assert!(!store.choose_ai(job, None, session(), &named("b")).unwrap());
    store.pick_ai(job, id, &named("b")).unwrap();
    assert!(!store.start_ai_automatic(job, &seen, session()).unwrap());
    assert!(
        !store
            .choose_ai(job, Some(&seen), session(), &named("a"))
            .unwrap()
    );
    // It works by itself since.
    let quiet = store.ai_choice(job).unwrap().unwrap();
    assert!(store.start_ai_automatic(job, &quiet, session()).unwrap());
    assert!(
        !store
            .choose_ai(job, Some(&quiet), session(), &named("a"))
            .unwrap()
    );
    // Another account since.
    store.stop_ai_automatic(job).unwrap();
    let old = session();
    app.connect(&v1(&server), None).await.unwrap();
    assert!(!store.start_ai_automatic(job, &quiet, old).unwrap());
    let late = store.choose_ai(job, Some(&quiet), old, &named("a"));
    assert!(matches!(late, Err(StoreError::NotFound)));
}

#[test]
fn a_limit_is_raised_only_with_a_yes() {
    let t = TestStore::new();
    let s = &t.store;
    let connect = |provider, address, reach| {
        let paid_by = match provider {
            Provider::Own => PaidBy::Nothing,
            _ => PaidBy::Key,
        };
        let session = s.connect_ai(provider, &url(address), paid_by, reach);
        session.unwrap().connection
    };
    let known = connect(Provider::OpenAi, "https://api.openai.com/v1", Reach::Public);
    let web = connect(Provider::Own, "https://ai.example/v1", Reach::Public);
    let home = connect(Provider::Own, "http://nas.local/v1", Reach::Home);
    let set = |limit| s.set_ai_limit(limit, false).unwrap();
    let tokens = |connection, most| set(AiLimit::Tokens { connection, most });
    let dollar = 1_000_000_000;
    assert!(!set(AiLimit::Dollars(5 * dollar + 1)));
    assert_eq!(s.ai_budget().unwrap().month_limit, 5 * dollar);
    assert!(set(AiLimit::Dollars(dollar)));
    assert!(!set(AiLimit::Dollars(2 * dollar)));
    // The first one lets those work that need one. For one at home it only takes something away.
    assert!(!tokens(known, Some(1)) && !tokens(web, Some(1)));
    assert!(tokens(home, Some(5)));
    assert!(!tokens(home, Some(6)) && !tokens(home, None));
    assert!(tokens(home, Some(4)));
    s.set_ai_token_limit(web, Some(9)).unwrap();
    s.set_ai_token_limit(known, Some(9)).unwrap();
    assert!(tokens(web, None), "nothing works without one there");
    assert!(!tokens(known, None), "it would pass the lower one of two");
    is_not_allowed(s.set_ai_limit(AiLimit::Dollars(u64::MAX), true));
}

/// Whatever the user changes, who waits looks again.
#[tokio::test]
async fn whoever_waits_hears_of_every_change() {
    let (app, server) = (App::new(), an_ai().await);
    let store = &app.store;
    let id = app.connect(&v1(&server), None).await.unwrap();
    app.choose(id, "a");
    let feed = app
        .store
        .add_feed(&url("https://a.example/feed"), "", None)
        .unwrap();
    let mut news = app.gate.ended_waits();
    type Change<'a> = (&'a str, Box<dyn Fn() + 'a>);
    let changes: Vec<Change> = vec![
        ("dollars", Box::new(|| store.set_ai_month_limit(1).unwrap())),
        ("tokens", Box::new(|| app.limit(id))),
        ("a choice", Box::new(|| app.choose(id, "b"))),
        (
            "the plan",
            Box::new(|| store.set_ai_plan_in_background(true).unwrap()),
        ),
        (
            "private",
            Box::new(|| store.set_feed_private(feed, true).unwrap()),
        ),
        (
            "a permission",
            Box::new(|| store.set_ai_allowed(feed, true).unwrap()),
        ),
        (
            "not private",
            Box::new(|| store.set_feed_private(feed, false).unwrap()),
        ),
        (
            "try again",
            Box::new(|| app.connections.try_again(id).unwrap()),
        ),
    ];
    for (name, change) in changes {
        news.mark_unchanged();
        change();
        assert!(news.has_changed().unwrap(), "{name}");
    }
    news.mark_unchanged();
    app.connect(&v1(&server), None).await.unwrap();
    assert!(news.has_changed().unwrap(), "connecting");
}

impl App {
    fn restart_without_cleaning(self) -> App {
        let App {
            folder,
            secrets,
            clock,
            ..
        } = self;
        let store = Store::open(&folder.join("test.db")).unwrap();
        App::on(store, folder, secrets, clock)
    }
}

#[test]
fn an_address_error_is_told() {
    let result = own("http://ai.example/v1", None, None);
    let is_https = matches!(result, Err(ConnectError::Address(AddressError::NeedsHttps)));
    assert!(is_https);
}
