//! Feeds in both directions, with a made-up server on this computer that can misbehave in many ways.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use feedstone_core::settings::Interval;
use feedstone_core::store::{
    Choice, Comparison, FeedError, FetchState, Node, ServerFeeds, Store, Taken,
};
use feedstone_core::sync::connect::{Session, SyncError};
use feedstone_core::sync::protocol::Kind;
use feedstone_core::sync::run::FeedSync;
use jiff::Timestamp;
use serde_json::json;
use url::form_urlencoded;
use uuid::Uuid;
use wiremock::{MockServer, Request, ResponseTemplate};

use crate::common::{all, serving, url};

use super::connect::{App, FEEDS, FRESHRSS, LOGIN, MINIFLUX, PASSWORD};

const ADD: &str = "/reader/api/0/subscription/edit";

#[derive(Clone, Debug)]
struct There {
    id: String,
    url: String,
    title: String,
    folder: Option<String>,
}

/// What the server does with a feed that is added.
#[derive(Clone, Default)]
enum Adding {
    #[default]
    Works,
    /// It says so, and is right.
    Refuses,
    /// It adds the feed and then answers with an error.
    AnswersWrong,
    /// It answers `OK`, and the feed is in the list only after so many more lists.
    IsLate(usize),
    /// The feed answers from another address there, and has this title.
    Follows(String, String),
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    feeds: Vec<There>,
    last_id: usize,
    adding: Adding,
    /// Those that come into the list later.
    late: Vec<(usize, There)>,
    /// What the list is instead.
    list: Option<ResponseTemplate>,
    login: Option<String>,
    /// The forms of all changes.
    changes: Vec<HashMap<String, String>>,
    paths: Vec<String>,
    /// Happens before the next answer to this path is sent.
    before: Option<(&'static str, Hook)>,
}

impl State {
    fn add(&mut self, url: &str, title: &str, folder: Option<&str>) -> String {
        self.last_id += 1;
        let feed = There {
            id: format!("feed/{}", self.last_id),
            url: url.into(),
            title: title.into(),
            folder: folder.map(Into::into),
        };
        let id = feed.id.clone();
        self.feeds.push(feed);
        id
    }

    fn list(&mut self) -> ResponseTemplate {
        for (wait, _) in &mut self.late {
            *wait = wait.saturating_sub(1);
        }
        let (come, late) = self.late.drain(..).partition(|(wait, _)| *wait == 0);
        self.late = late;
        let come: Vec<(usize, There)> = come;
        self.feeds.extend(come.into_iter().map(|(_, feed)| feed));
        if let Some(list) = &self.list {
            return list.clone();
        }
        list_of(&self.feeds)
    }

    fn change(&mut self, form: HashMap<String, String>) -> ResponseTemplate {
        let url = form["s"].strip_prefix("feed/").unwrap().to_owned();
        let folder = form
            .get("a")
            .map(|label| label["user/-/label/".len()..].to_owned());
        self.changes.push(form);
        let refused = ResponseTemplate::new(400).set_body_string("Bad Request!");
        if self.feeds.iter().any(|feed| feed.url == url) {
            return refused;
        }
        let ok = ResponseTemplate::new(200).set_body_string("OK");
        let folder = folder.as_deref();
        match self.adding.clone() {
            Adding::Works => {
                self.add(&url, "Sent", folder);
                ok
            }
            Adding::Refuses => refused,
            Adding::AnswersWrong => {
                self.add(&url, "Sent", folder);
                ResponseTemplate::new(500)
            }
            Adding::IsLate(lists) => {
                self.add(&url, "Sent", folder);
                let feed = self.feeds.pop().unwrap();
                self.late.push((lists + 1, feed));
                ok
            }
            Adding::Follows(url, title) => {
                if self.feeds.iter().all(|feed| feed.url != url) {
                    self.add(&url, &title, folder);
                }
                ok
            }
        }
    }
}

fn list_of(feeds: &[There]) -> ResponseTemplate {
    let feeds: Vec<_> = feeds
        .iter()
        .map(|feed| {
            let label = feed.folder.as_ref();
            let folders = label.map(|label| json!({ "id": "user/-/label/x", "label": label }));
            let folders: Vec<_> = folders.into_iter().collect();
            json!({ "id": feed.id, "url": feed.url, "title": feed.title, "categories": folders })
        })
        .collect();
    ResponseTemplate::new(200).set_body_json(json!({ "subscriptions": feeds }))
}

struct Reader {
    server: MockServer,
    state: Arc<Mutex<State>>,
}

impl Reader {
    async fn new() -> Reader {
        let state = Arc::new(Mutex::new(State::default()));
        let there = state.clone();
        let answer = move |request: &Request| {
            let at = request.url.path().to_owned();
            // Whatever happens meanwhile can use the server.
            let mut before = None;
            {
                let mut state = there.lock().unwrap();
                state.paths.push(at.clone());
                if state.before.as_ref().is_some_and(|(path, _)| *path == at) {
                    before = state.before.take();
                }
            }
            let answer = {
                let mut state = there.lock().unwrap();
                match &*at {
                    LOGIN => {
                        let login = state.login.clone().unwrap_or(FRESHRSS.into());
                        ResponseTemplate::new(200).set_body_string(login)
                    }
                    "/reader/api/0/token" => ResponseTemplate::new(200).set_body_string("token"),
                    FEEDS => state.list(),
                    ADD => {
                        let form = form_urlencoded::parse(&request.body);
                        state.change(form.into_owned().collect())
                    }
                    _ => ResponseTemplate::new(404),
                }
            };
            if let Some((_, happens)) = before {
                happens();
            }
            answer
        };
        let server = serving(answer).await;
        Reader { server, state }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn add(&self, url: &str, title: &str, folder: Option<&str>) -> String {
        self.state().add(url, title, folder)
    }

    fn remove(&self, url: &str) {
        self.state().feeds.retain(|feed| feed.url != url);
    }

    /// The addresses that were sent, in their order.
    fn sent(&self) -> Vec<String> {
        let changes = &self.state().changes;
        let sent = changes
            .iter()
            .map(|form| form["s"]["feed/".len()..].to_owned());
        sent.collect()
    }

    fn urls(&self) -> Vec<String> {
        let feeds = self.state().feeds.clone();
        feeds.into_iter().map(|feed| feed.url).collect()
    }

    fn before(&self, path: &'static str, happens: impl FnOnce() + Send + 'static) {
        self.state().before = Some((path, Box::new(happens)));
    }
}

/// The app beside a server.
struct Two {
    app: App,
    reader: Reader,
}

impl Two {
    async fn new() -> Two {
        let two = Two {
            app: App::new(),
            reader: Reader::new().await,
        };
        two.connect().await;
        two
    }

    async fn connect(&self) {
        self.app
            .connect(&self.reader.server.uri(), PASSWORD)
            .await
            .unwrap();
    }

    /// Connected, and the user chose already.
    async fn chosen(choice: Choice) -> Two {
        let two = Two::new().await;
        two.choose(choice).await;
        two
    }

    fn open(&self) -> Result<Session, SyncError> {
        self.app.connections.open(&*self.app.secrets)
    }

    fn session(&self) -> Session {
        self.app
            .connections
            .open_to_choose(&*self.app.secrets)
            .unwrap()
    }

    async fn compare(&self) -> Comparison {
        self.session().compare_feeds().await.unwrap()
    }

    /// As the user does it: after looking.
    async fn choose(&self, choice: Choice) -> Taken {
        let seen = self.compare().await.new;
        self.session().choose(choice, seen).await.unwrap()
    }

    async fn sync(&self) -> FeedSync {
        let done = self.try_sync().await;
        assert!(done.ended.is_ok(), "{done:?}");
        done
    }

    async fn try_sync(&self) -> FeedSync {
        let session = self.open().unwrap();
        session.start_sync().await;
        session.sync_feeds().await
    }

    fn store(&self) -> &Store {
        &self.app.store
    }

    fn follow(&self, link: &str) -> Uuid {
        follow(self.store(), link, "Ours")
    }

    fn followed(&self) -> Vec<String> {
        followed(self.store())
    }

    fn notes(&self) -> ServerFeeds {
        self.store().server_feeds().unwrap().unwrap()
    }

    fn connection(&self) -> Uuid {
        self.app.server().unwrap().id
    }

    /// All that is stored, to see that nothing changed.
    fn everything(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        all(&self.app.sql())
    }

    fn restart(self) -> Two {
        let Two { app, reader } = self;
        let app = app.restart();
        Two { app, reader }
    }

    /// Lets the wait of each feed end that was not taken.
    fn wait_is_over(&self) {
        let sql = "UPDATE server_feed SET next_at = '2020-01-01T00:00:00.000000000Z'
            WHERE next_at IS NOT NULL";
        self.app.sql().execute_batch(sql).unwrap();
    }

    fn state_of(&self, feed: Uuid) -> Vec<String> {
        let sql = self.app.sql();
        let mut rows = sql
            .prepare("SELECT state FROM server_feed WHERE feed_id = ?1 ORDER BY id")
            .unwrap();
        let rows = rows.query_map([feed.as_bytes()], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }
}

/// Follows a feed that answered once.
fn follow(store: &Store, link: &str, title: &str) -> Uuid {
    let feed = store.add_feed(&url(link), title, None).unwrap();
    answered(store, feed);
    feed
}

fn answered(store: &Store, feed: Uuid) {
    let state = FetchState {
        interval: Some(Duration::from_secs(3_600)),
        next_at: Some(Timestamp::now() + Duration::from_secs(3_600)),
        ..FetchState::default()
    };
    store.set_fetch_state(feed, &state).unwrap();
}

fn followed(store: &Store) -> Vec<String> {
    let feeds = store.feeds().unwrap().into_iter();
    let mut feeds: Vec<_> = feeds.map(|feed| String::from(feed.url)).collect();
    feeds.sort();
    feeds
}

/// The tree as text: `Folder[feed feed] feed`.
fn tree(store: &Store) -> String {
    fn show(store: &Store, nodes: &[Node]) -> String {
        let shown = nodes.iter().map(|node| match node {
            Node::Folder { name, children, .. } => format!("{name}[{}]", show(store, children)),
            Node::Feed { feed_id, .. } => {
                let url = store.feed(*feed_id).unwrap().unwrap().url;
                url.host_str().unwrap().trim_end_matches(".example").into()
            }
        });
        shown.collect::<Vec<_>>().join(" ")
    }
    show(store, &store.tree().unwrap())
}

const A: &str = "https://a.example/feed";
const B: &str = "https://b.example/feed";
const C: &str = "https://c.example/feed";

#[tokio::test]
async fn the_first_screen_changes_nothing() {
    let two = Two::new().await;
    let [a, _, private] = [A, B, "https://p.example/feed?token=abc"].map(|link| two.follow(link));
    let silent = two.store().add_feed(&url(C), "", None).unwrap();
    two.reader.add(B, "B", None);
    two.reader.add("https://d.example/feed", "D", Some("New"));
    let before = two.everything();
    let seen = two.compare().await;
    assert_eq!((seen.here, seen.there, seen.shared, seen.new), (4, 2, 1, 1));
    assert_eq!((seen.to_send, seen.unanswered), (vec![a], vec![silent]));
    assert_eq!(seen.left_out, 1);
    assert_eq!(two.everything(), before);
    assert!(two.app.server().unwrap().needs_choice);
    // Nor does a sync before the choice, which does not even ask.
    let asked = two.reader.state().paths.len();
    assert!(matches!(two.open(), Err(SyncError::NotChosen)));
    assert_eq!(two.everything(), before);
    assert_eq!(two.reader.state().paths.len(), asked);
    assert!(two.reader.sent().is_empty());
    assert!(two.store().feed(private).unwrap().is_some());
}

#[tokio::test]
async fn both_sides_come_together() {
    let two = Two::new().await;
    for link in [A, B] {
        two.follow(link);
    }
    two.reader.add(B, "B", None);
    two.reader.add(C, "C", None);
    let taken = two.choose(Choice::Both).await;
    assert_eq!((taken.added, taken.waiting), (1, 0));
    assert!(!two.app.server().unwrap().needs_choice);
    let done = two.sync().await;
    assert_eq!((done.sent, done.is_more_to_send), (1, false));
    assert_eq!(two.followed(), [A, B, C]);
    assert_eq!(two.reader.sent(), [A]);
    // What was read before the choice is for the server too, but not of the feed that came from there.
    let marks = "SELECT count(*) FROM server_feed WHERE brings_marks = 1";
    assert_eq!(two.app.count(marks), 2);
    // It has come to rest.
    let before = two.everything();
    assert_eq!(two.sync().await.sent, 0);
    assert_eq!(two.everything(), before);
    assert_eq!(two.reader.sent().len(), 1);
}

#[tokio::test]
async fn only_taking_keeps_our_feeds_here() {
    let two = Two::new().await;
    for link in [A, B] {
        two.follow(link);
    }
    two.reader.add(B, "B", None);
    two.reader.add(C, "C", None);
    two.choose(Choice::Take).await;
    two.sync().await;
    assert_eq!(two.followed(), [A, B, C]);
    assert!(two.reader.sent().is_empty());
    let marks = "SELECT count(*) FROM server_feed WHERE brings_marks = 1";
    assert_eq!(two.app.count(marks), 0);
    // Later changes go both ways.
    let later = "https://later.example/feed";
    two.follow(later);
    two.sync().await;
    assert_eq!(two.reader.sent(), [later]);
    // One that stayed here is added on the phone after all: it is one feed.
    let a = two.store().feeds().unwrap()[0].id;
    assert_eq!(two.state_of(a), ["stays"]);
    two.reader.add(A, "A", None);
    assert_eq!(two.sync().await.taken.added, 0);
    assert_eq!(two.state_of(a), ["there"]);
}

#[tokio::test]
async fn a_feed_added_here_goes_to_its_first_folder_there() {
    let two = Two::chosen(Choice::Both).await;
    let (a, b, c) = (two.follow(A), two.follow(B), two.follow(C));
    let store = two.store();
    let outer = store.create_folder(None, "Outer").unwrap();
    let inner = store.create_folder(Some(outer), "Inner <b>").unwrap();
    store.move_node(a, Some(inner), None).unwrap();
    // The name is the address of a private feed.
    let hidden = store
        .create_folder(None, "https://x.example/?token=1")
        .unwrap();
    store.move_node(b, Some(hidden), None).unwrap();
    two.sync().await;
    let folders: Vec<_> = two
        .reader
        .state()
        .feeds
        .iter()
        .map(|f| f.folder.clone())
        .collect();
    assert_eq!(folders, [Some("Inner <b>".into()), None, None]);
    for feed in [a, b, c] {
        assert_eq!(two.state_of(feed), ["there"]);
    }
}

#[tokio::test]
async fn what_is_private_or_at_home_never_leaves() {
    let two = Two::new().await;
    let store = two.store();
    for link in [
        "https://t.example/feed?token=abc",
        "https://t.example/rss/a1b2c3d4e5f6a7b8c9d0e1f2",
        "https://ana:secret@l.example/feed",
        "http://192.168.1.5/feed",
        "http://[fd00::1]/feed",
        "http://nas.local/feed",
        "http://localhost/feed",
    ] {
        two.follow(link);
    }
    let marked = two.follow("https://marked.example/feed");
    store.set_feed_private(marked, true).unwrap();
    // The login itself stays here also when the user calls the feed public.
    let login = two.follow("https://ana:other@public.example/feed");
    store.set_feed_private(login, false).unwrap();
    let allowed = two.follow("http://nas.lan:8080/feed");
    store.allow_host(allowed, "nas.lan", 8080).unwrap();
    // Another spelling of a private one that was removed.
    let removed = two.follow("https://gone.example/feed");
    store.set_feed_private(removed, true).unwrap();
    store.remove_feed(removed).unwrap();
    two.follow("https://gone.example/feed/");
    // A name that led to the internet once, and now leads home.
    let moved = two.follow("https://moved.example/feed");
    let state = FetchState {
        last_error: Some(FeedError::BlockedAddress),
        ..store.fetch_state(moved).unwrap()
    };
    store.set_fetch_state(moved, &state).unwrap();
    two.follow(&format!("{A}#s3cret"));

    let seen = two.compare().await;
    assert_eq!(
        (seen.to_send.len(), seen.left_out, seen.unanswered.len()),
        (1, 11, 1)
    );
    two.choose(Choice::Both).await;
    two.sync().await;
    assert_eq!(two.reader.sent(), [A]);
}

#[tokio::test]
async fn a_feed_that_never_answered_is_not_sent() {
    let two = Two::chosen(Choice::Both).await;
    let feed = two.store().add_feed(&url(A), "A", None).unwrap();
    two.sync().await;
    let failed = FetchState {
        last_error: Some(FeedError::NotFound),
        failures: 1,
        ..FetchState::default()
    };
    two.store().set_fetch_state(feed, &failed).unwrap();
    two.sync().await;
    assert!(two.reader.sent().is_empty());
    answered(two.store(), feed);
    // It is made private between the look at the list and its turn.
    let store = two.app.store.clone();
    two.reader
        .before(FEEDS, move || store.set_feed_private(feed, true).unwrap());
    two.sync().await;
    assert!(two.reader.sent().is_empty());
    two.store().set_feed_private(feed, false).unwrap();
    two.sync().await;
    assert_eq!(two.reader.sent(), [A]);
}

#[tokio::test]
async fn a_feed_added_there_comes_into_the_folder_of_that_name() {
    let two = Two::chosen(Choice::Take).await;
    two.store().create_folder(None, "News").unwrap();
    two.reader.add(A, "Server \u{ff06} me", Some("News"));
    two.reader.add(B, "B", Some("News/Deep"));
    two.reader.add(C, "", None);
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (3, 0));
    assert_eq!(tree(two.store()), "News[a] c News/Deep[b]");
    let infos = two.store().feed_infos().unwrap();
    let a = infos.iter().find(|info| info.feed.url == url(A)).unwrap();
    assert_eq!(a.title, "Server & me");
    // It is new for its own server, and nobody was asked yet.
    assert!(
        two.store()
            .fetch_state(a.feed.id)
            .unwrap()
            .next_at
            .is_none()
    );
}

#[tokio::test]
async fn a_feed_removed_here_stays_there_and_does_not_come_back() {
    let two = Two::chosen(Choice::Both).await;
    let (a, b) = (two.follow(A), two.follow(B));
    two.sync().await;
    two.store().remove_feed(a).unwrap();
    two.sync().await;
    assert_eq!(
        (two.followed(), two.reader.urls()),
        (vec![B.into()], vec![A.into(), B.into()])
    );
    // The server gives all its feeds new IDs.
    for feed in &mut two.reader.state().feeds {
        feed.id += "1";
    }
    two.sync().await;
    assert_eq!(two.followed(), [B]);
    // It is gone from there for a day, as after an old backup.
    let feeds = two.reader.state().feeds.clone();
    two.reader.remove(A);
    two.sync().await;
    two.reader.state().feeds = feeds;
    two.sync().await;
    assert_eq!(two.followed(), [B]);
    // Undo is no new feed.
    two.store().restore_feed(a).unwrap();
    let sent = two.reader.sent().len();
    two.sync().await;
    assert_eq!(
        (two.state_of(a), two.state_of(b)),
        (vec!["there".into()], vec!["there".into()])
    );
    assert_eq!(two.reader.sent().len(), sent);
    assert!(two.notes().gone.is_empty());
}

#[tokio::test]
async fn a_feed_that_is_removed_while_it_is_sent_does_not_come_back() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    let store = two.app.store.clone();
    two.reader
        .before(ADD, move || store.remove_feed(a).unwrap());
    two.sync().await;
    two.sync().await;
    assert_eq!(two.reader.urls(), [A]);
    assert!(two.followed().is_empty());
}

#[tokio::test]
async fn a_feed_removed_there_waits_for_the_user() {
    let two = Two::chosen(Choice::Both).await;
    let [a, b, c] = [A, B, C].map(|link| two.follow(link));
    let last = two.follow("https://last.example/feed");
    two.sync().await;
    for link in [A, B, C] {
        two.reader.remove(link);
    }
    two.sync().await;
    assert_eq!(two.followed().len(), 4, "nothing goes without a yes");
    assert_eq!(two.notes().gone, [a, b, c]);
    assert_eq!(two.reader.sent().len(), 4, "nor is it sent again");
    let connection = two.connection();
    let store = two.store();
    assert_eq!(
        store.remove_gone_feeds(connection, &[a, last]).unwrap(),
        Some(1)
    );
    assert_eq!(
        store.keep_gone_feeds(connection, &[b, last]).unwrap(),
        Some(1)
    );
    assert_eq!(two.notes().gone, [c]);
    two.sync().await;
    assert_eq!(two.followed(), [B, C, "https://last.example/feed"]);
    assert_eq!(two.reader.sent().len(), 4);
    // Undo brings the question back.
    store.restore_feed(a).unwrap();
    two.sync().await;
    assert_eq!(two.notes().gone, [a, c]);
    // The server has them again, so there is no question any more.
    for link in [A, B, C] {
        two.reader.add(link, "Back", None);
    }
    assert_eq!(two.sync().await.taken.added, 0);
    assert!(two.notes().gone.is_empty());
    assert_eq!(two.state_of(b), ["there"]);
    // An answer that comes too late removes nothing.
    assert_eq!(
        store.remove_gone_feeds(connection, &[a, b, c]).unwrap(),
        Some(0)
    );
    assert_eq!(two.followed().len(), 4);
}

/// The user removed it on both sides, so what somebody adds there now is new.
#[tokio::test]
async fn a_feed_removed_on_both_sides_can_come_again() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    two.follow(B);
    two.sync().await;
    two.reader.remove(A);
    two.sync().await;
    two.store()
        .remove_gone_feeds(two.connection(), &[a])
        .unwrap();
    two.sync().await;
    assert_eq!(two.followed(), [B]);
    two.reader.add(A, "A", None);
    assert_eq!(two.sync().await.taken.added, 1);
    assert_eq!(two.followed(), [A, B]);
    // Added here again after it was removed on both sides: it is sent like any other.
    two.store().remove_feed(a).unwrap();
    two.reader.remove(A);
    two.sync().await;
    assert_eq!(two.follow(A), a);
    two.sync().await;
    assert_eq!(two.reader.urls(), [B, A]);
}

#[tokio::test]
async fn the_server_knows_a_feed_that_is_private_later() {
    let two = Two::chosen(Choice::Both).await;
    let (a, b) = (two.follow(A), two.follow(B));
    two.sync().await;
    assert!(two.notes().known_private.is_empty());
    two.store().set_feed_private(a, true).unwrap();
    // The answer to this one was lost, so the server may know it.
    let c = two.follow(C);
    two.reader.state().adding = Adding::Refuses;
    two.sync().await;
    two.store().set_feed_private(c, true).unwrap();
    assert_eq!(two.notes().known_private, [a, c]);
    two.wait_is_over();
    two.sync().await;
    assert_eq!(two.reader.sent().len(), 3, "it is not sent again");
    assert_eq!(two.state_of(b), ["there"]);
}

#[tokio::test]
async fn an_add_without_an_answer_is_looked_up() {
    let two = Two::chosen(Choice::Both).await;
    two.reader.state().adding = Adding::AnswersWrong;
    let a = two.follow(A);
    assert_eq!(two.sync().await.sent, 1);
    assert_eq!(two.state_of(a), ["there"]);

    // The server still loads the feed when it is asked for its list.
    two.reader.state().adding = Adding::IsLate(1);
    let b = two.follow(B);
    assert_eq!(two.sync().await.sent, 0);
    assert_eq!(two.state_of(b), ["sending"]);
    let done = two.sync().await;
    assert_eq!(done.taken.added, 0);
    assert_eq!(two.state_of(b), ["there"]);
    assert_eq!(two.reader.sent(), [A, B]);
    assert_eq!(two.followed(), [A, B]);
}

/// `OK` is no proof.
#[tokio::test]
async fn a_feed_that_the_server_does_not_take_waits_longer_each_time_and_ends() {
    let two = Two::chosen(Choice::Both).await;
    two.reader.state().adding = Adding::Refuses;
    let (a, b) = (two.follow(A), two.follow(B));
    two.sync().await;
    assert_eq!(two.reader.sent(), [A, B], "one bad feed holds up no other");
    for _ in 0..3 {
        two.sync().await;
    }
    assert_eq!(two.reader.sent().len(), 2, "each waits first");
    for _ in 0..40 {
        two.wait_is_over();
        two.sync().await;
    }
    let tries = two.reader.sent().len();
    assert!((20..=40).contains(&tries), "{tries}");
    assert_eq!(two.notes().not_taken, [a, b]);
    assert_eq!(two.followed(), [A, B]);
    // It is there after all.
    two.reader.add(A, "A", None);
    two.sync().await;
    assert_eq!(two.notes().not_taken, [b]);
}

/// The app ends right after the request went out.
#[tokio::test]
async fn a_crash_while_sending_doubles_nothing() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    let store = two.store();
    assert_eq!(store.feeds_to_send(two.connection()).unwrap(), [a]);
    let sent = store.note_sending(two.connection(), a).unwrap().unwrap();
    assert_eq!((sent.url.as_str(), sent.folder), (A, None));
    two.reader.add(A, "A", None);
    let two = two.restart();
    let done = two.sync().await;
    assert_eq!((done.taken.added, done.sent), (0, 0));
    assert_eq!(two.state_of(a), ["there"]);
    assert_eq!(two.followed(), [A]);
}

#[tokio::test]
async fn a_list_that_is_empty_cut_or_broken_changes_nothing() {
    let two = Two::chosen(Choice::Both).await;
    for link in [A, B] {
        two.follow(link);
    }
    let removed = two.follow(C);
    two.sync().await;
    two.store().remove_feed(removed).unwrap();
    two.sync().await;
    let before = two.everything();
    let body = |text: &str| ResponseTemplate::new(200).set_body_string(text);
    let whole = json!({ "id": "feed/1", "url": A, "title": "A", "categories": [] });
    for (list, is_error) in [
        (body(r#"{"subscriptions":[]}"#), false),
        (body("[]"), true),
        (body("{}"), true),
        (body(""), true),
        (body("<html>Please log in</html>"), true),
        (body(r#"{"subscriptions":[{"id":"feed/1","#), true),
        (ResponseTemplate::new(500), true),
        (
            body(&json!({ "subscriptions": [whole, { "id": 7 }] }).to_string()),
            false,
        ),
        (
            body(
                &json!({ "subscriptions": [{ "id": "feed/1", "url": "nonsense" },
            { "id": "feed/2" }, { "id": "feed/3", "url": "ftp://c.example/" }] })
                .to_string(),
            ),
            false,
        ),
    ] {
        two.reader.state().list = Some(list);
        assert_eq!(two.try_sync().await.ended.is_err(), is_error);
        assert_eq!(two.everything(), before);
    }
    assert_eq!(two.reader.sent().len(), 3);
}

/// As after a backup or a new installation: the same feeds in another order, and old IDs that now stand for
/// others.
#[tokio::test]
async fn a_restored_server_mixes_up_no_feed() {
    let two = Two::chosen(Choice::Both).await;
    let ids = [A, B, C].map(|link| two.follow(link));
    two.sync().await;
    let old = two.reader.state().feeds.clone();
    {
        let mut state = two.reader.state();
        let ids: Vec<_> = state.feeds.iter().map(|feed| feed.id.clone()).collect();
        for (feed, id) in state.feeds.iter_mut().zip(ids.iter().cycle().skip(1)) {
            feed.id.clone_from(id);
        }
    }
    let done = two.sync().await;
    assert_eq!((done.taken.added, done.sent), (0, 0));
    assert!(two.notes().gone.is_empty());
    let list = two.reader.state().feeds.clone();
    for (feed, there) in ids.iter().zip(&list) {
        let sql = "SELECT there_id FROM server_feed WHERE feed_id = ?1";
        let id: String = two
            .app
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0))
            .unwrap();
        assert_eq!(id, there.id);
    }
    // An older one, without the last feed and with one that was removed since.
    two.reader.state().feeds.truncate(2);
    two.reader.add("https://old.example/feed", "Old", None);
    two.sync().await;
    assert_eq!(two.notes().gone, [ids[2]]);
    assert_eq!(two.followed().len(), 4);
    two.reader.state().feeds = old;
    two.sync().await;
    assert_eq!(two.followed().len(), 4);
    assert_eq!(two.reader.sent().len(), 3);
}

#[tokio::test]
async fn an_id_with_another_address_is_another_feed() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    two.sync().await;
    // The same one, which the server now asks through https or writes with a slash.
    two.reader.state().feeds[0].url = format!("{A}/");
    two.sync().await;
    assert_eq!(
        (two.state_of(a), two.followed().len()),
        (vec!["there".into()], 1)
    );
    two.reader.state().feeds[0].url = B.into();
    assert_eq!(two.sync().await.taken.added, 1);
    assert_eq!(two.notes().gone, [a]);
    assert_eq!(two.followed(), [A, B]);
}

#[tokio::test]
async fn two_spellings_are_one_feed() {
    let two = Two::new().await;
    let a = two.follow(A);
    two.reader.add("http://a.example/feed", "A", None);
    let id = two.reader.add("https://a.example/feed/", "A", None);
    // Two there and none here are one here too.
    two.reader.add("http://n.example/feed", "N", None);
    two.reader.add("https://n.example/feed", "N", None);
    assert_eq!(two.compare().await.new, 1);
    assert_eq!(two.choose(Choice::Both).await.added, 1);
    two.sync().await;
    assert!(two.reader.sent().is_empty());
    assert_eq!(two.followed().len(), 2);
    assert_eq!(two.state_of(a), ["there", "there"]);
    // One of the two goes, and the feed is still there.
    two.reader.state().feeds.retain(|feed| feed.id != id);
    two.sync().await;
    assert!(two.notes().gone.is_empty());
    assert_eq!(two.state_of(a), ["there"]);
}

/// The server follows a redirect and calls the feed by its new address.
#[tokio::test]
async fn a_feed_that_moves_on_its_way_is_not_doubled() {
    let two = Two::chosen(Choice::Both).await;
    let feed = follow(two.store(), "https://a.example/rss", "Tea & more");
    let there = "https://a.example/feeds/all.xml";
    two.reader.state().adding = Adding::Follows(there.into(), "Tea \u{ff06} more".into());
    two.sync().await;
    assert_eq!(two.followed(), ["https://a.example/rss"]);
    assert_eq!(two.state_of(feed), ["there"]);
    // Somebody adds others meanwhile, which only look alike.
    let other = follow(two.store(), "https://x.example/rss", "Same");
    two.reader.state().adding = Adding::Refuses;
    let state = two.reader.state.clone();
    two.reader.before(ADD, move || {
        state
            .lock()
            .unwrap()
            .add("https://y.example/rss", "Same", None);
        state
            .lock()
            .unwrap()
            .add("https://x.example/comments", "Comments", None);
    });
    assert_eq!(two.sync().await.taken.added, 2);
    assert_eq!(two.state_of(other), ["sending"]);
}

/// Both of ours are one there, so the second one would be sent for ever.
#[tokio::test]
async fn the_second_of_two_feeds_that_are_one_there_stays_here() {
    let two = Two::chosen(Choice::Both).await;
    let first = two.follow(A);
    let second = two.follow("https://a.example/feed/");
    two.reader.state().adding = Adding::Follows(A.into(), "A".into());
    two.sync().await;
    let states = [two.state_of(first), two.state_of(second)];
    assert_eq!(states, [["there"], ["stays"]]);
    two.wait_is_over();
    two.sync().await;
    assert_eq!(two.reader.sent().len(), 2);
    assert_eq!(two.followed().len(), 2);
}

fn many(two: &Two, name: &str, count: usize) {
    for n in 0..count {
        two.reader.add(
            &format!("https://{name}{n}.example/feed"),
            "Many",
            Some("Many"),
        );
    }
}

#[tokio::test]
async fn more_than_100_new_feeds_wait() {
    let two = Two::chosen(Choice::Both).await;
    many(&two, "few", 100);
    assert_eq!(two.sync().await.taken.added, 100);
    // Slowly is no way around it.
    many(&two, "one", 1);
    for _ in 0..2 {
        let taken = two.sync().await.taken;
        assert_eq!((taken.added, taken.waiting), (0, 1));
    }
    let waiting = two.notes().waiting;
    assert_eq!(waiting[0].host, "one0.example");
    // Our own go on meanwhile.
    two.follow(A);
    assert_eq!(two.sync().await.sent, 1);

    many(&two, "two", 1);
    two.sync().await;
    let connection = two.connection();
    let ids = [waiting[0].id.clone()];
    assert_eq!(two.store().let_feeds_in(connection, &ids).unwrap(), Some(1));
    // Only the one that the user saw comes in with their yes, and the count begins again.
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (2, 0));
    assert_eq!(two.followed().len(), 103);
    assert!(two.notes().waiting.is_empty());

    many(&two, "no", 101);
    two.sync().await;
    let ids: Vec<_> = two
        .notes()
        .waiting
        .into_iter()
        .map(|feed| feed.id)
        .collect();
    assert_eq!(ids.len(), 101);
    assert_eq!(
        two.store().leave_feeds_there(connection, &ids).unwrap(),
        Some(101)
    );
    for feed in &mut two.reader.state().feeds {
        feed.id += "0";
    }
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (0, 0));
    // One of them after all, by hand.
    two.follow("https://no5.example/feed");
    let sent = two.reader.sent().len();
    two.sync().await;
    assert_eq!((two.followed().len(), two.reader.sent().len()), (104, sent));
}

/// Between the look and the click.
#[tokio::test]
async fn only_as_many_come_first_as_the_user_saw() {
    let two = Two::new().await;
    many(&two, "seen", 150);
    let seen = two.compare().await;
    assert_eq!(seen.new, 150);
    many(&two, "unseen", 1);
    let taken = two.session().choose(Choice::Both, seen.new).await.unwrap();
    assert_eq!((taken.added, taken.waiting), (0, 151));

    let two = Two::new().await;
    many(&two, "seen", 150);
    assert_eq!(two.choose(Choice::Take).await.added, 150);
    // They were the user's choice, and do not count.
    many(&two, "later", 100);
    assert_eq!(two.sync().await.taken.added, 100);
}

/// Whatever the user does between two steps, no answer of the server before is written.
#[tokio::test]
async fn nothing_is_written_after_the_user_disconnected() {
    for reconnects in [false, true] {
        for path in [FEEDS, ADD] {
            let two = Two::chosen(Choice::Both).await;
            two.follow(A);
            two.reader.add(B, "B", None);
            let connections = two.app.connections.clone();
            let store = two.app.store.clone();
            two.reader.before(path, move || match reconnects {
                false => connections.disconnect().unwrap(),
                // As `accept_password` does for the same server.
                true => {
                    let server = store.server().unwrap().unwrap();
                    let new = Uuid::now_v7();
                    store
                        .accept_password(new, &server.address, &server.name)
                        .unwrap();
                }
            });
            let before = two.followed();
            let done = two.try_sync().await;
            assert!(
                matches!(done.ended, Err(SyncError::NotConnected)),
                "{done:?}"
            );
            if path == FEEDS {
                assert_eq!(two.followed(), before);
                assert_eq!(two.app.count("SELECT count(*) FROM server_feed"), 0);
            }
            if !reconnects {
                assert_eq!(two.app.count("SELECT count(*) FROM server_feed"), 0);
            }
        }
    }
}

/// The transaction itself looks, because the user can act after the last check of the session.
#[tokio::test]
async fn each_write_compares_the_connection() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    let store = two.store();
    let old = two.connection();
    let feeds = feedstone_core::sync::protocol::read_feeds(
        Kind::FreshRss,
        &json!({ "subscriptions": [{ "id": "feed/9", "url": B }] }).to_string(),
    )
    .unwrap();
    two.connect().await;
    let before = two.everything();
    assert_eq!(
        store
            .take_server_feeds(old, Kind::FreshRss, &feeds)
            .unwrap(),
        None
    );
    let kind = Kind::FreshRss;
    assert!(
        store
            .compare_server_feeds(old, kind, &feeds)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .choose_first_sync(old, kind, Choice::Take, 9, &feeds)
            .unwrap(),
        None
    );
    assert!(store.feeds_to_send(old).unwrap().is_empty());
    assert!(store.note_sending(old, a).unwrap().is_none());
    assert_eq!(store.remove_gone_feeds(old, &[a]).unwrap(), None);
    assert_eq!(store.keep_gone_feeds(old, &[a]).unwrap(), None);
    assert_eq!(store.let_feeds_in(old, &["x".into()]).unwrap(), None);
    assert_eq!(store.leave_feeds_there(old, &["x".into()]).unwrap(), None);
    assert_eq!(two.everything(), before);
    // Nor does a second click choose again.
    let new = two.connection();
    assert_eq!(
        store
            .choose_first_sync(new, kind, Choice::Take, 9, &feeds)
            .unwrap(),
        None
    );
    assert_eq!(two.everything(), before);
}

/// Everything that was known goes with the server, and the user chooses anew for the next one.
#[tokio::test]
async fn another_server_begins_from_nothing() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    two.sync().await;
    let other = Reader::new().await;
    two.app
        .connect(&other.server.uri(), PASSWORD)
        .await
        .unwrap();
    assert!(two.app.server().unwrap().needs_choice);
    let two = Two {
        reader: other,
        ..two
    };
    assert_eq!(two.compare().await.to_send, [a]);
    two.choose(Choice::Take).await;
    two.sync().await;
    assert!(two.reader.sent().is_empty());
    assert_eq!(two.followed(), [A]);
}

/// FreshRSS was replaced by Miniflux: the known IDs mean nothing, and nothing is taken for removed.
#[tokio::test]
async fn another_kind_asks_the_user_to_choose_again() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    let removed = two.follow(C);
    two.sync().await;
    two.store().remove_feed(removed).unwrap();
    {
        let mut state = two.reader.state();
        state.login = Some(MINIFLUX.into());
        state.feeds.clear();
        state.add(B, "B", None);
    }
    let two = two.restart();
    assert!(two.try_sync().await.ended.is_err());
    let server = two.app.server().unwrap();
    assert_eq!(
        (server.new_kind, server.needs_choice),
        (Some(Kind::Miniflux), true)
    );
    let seen = two.compare().await;
    assert_eq!((seen.to_send, seen.new), (vec![a], 1));
    two.choose(Choice::Both).await;
    let server = two.app.server().unwrap();
    assert_eq!((server.kind, server.new_kind), (Kind::Miniflux, None));
    two.sync().await;
    assert_eq!(two.reader.urls(), [B, A]);
    assert_eq!(two.followed(), [A, B]);
}

/// Two of our feeds become one: what the server has stays that of the one that is left.
#[tokio::test]
async fn the_notes_of_two_feeds_that_become_one_move() {
    for there in [vec!["http"], vec!["https"], vec!["http", "https"]] {
        let two = Two::chosen(Choice::Both).await;
        let old = two.follow("http://m.example/feed");
        let new = two.follow("https://m.example/feed");
        two.follow(A);
        // The other one could not be sent.
        two.sync().await;
        two.reader.state().feeds.retain(|feed| {
            feed.url == A
                || there
                    .iter()
                    .any(|scheme| feed.url == format!("{scheme}://m.example/feed"))
        });
        two.sync().await;
        let settled = two
            .store()
            .settle_address(old, &url("https://m.example/feed"))
            .unwrap();
        assert_eq!(settled, new);
        assert_eq!(two.state_of(old), Vec::<String>::new());
        assert_eq!(two.state_of(new), vec!["there"; there.len()], "{there:?}");
        let sent = two.reader.sent().len();
        let taken = two.sync().await.taken;
        assert_eq!((taken.added, two.followed().len()), (0, 2));
        assert_eq!(two.reader.sent().len(), sent);
        assert!(two.notes().gone.is_empty());
    }
    // What the user wants for one of them holds for both.
    let two = Two::new().await;
    let old = two.follow("http://m.example/feed");
    two.choose(Choice::Take).await;
    let new = two.follow("https://m.example/feed");
    two.store()
        .settle_address(old, &url("https://m.example/feed"))
        .unwrap();
    assert_eq!(two.state_of(new), ["stays"]);
    two.sync().await;
    assert!(two.reader.sent().is_empty());
}

/// A stopped feed is replaced by another one.
#[tokio::test]
async fn a_replacement_is_added_and_the_old_one_stays_there() {
    let two = Two::chosen(Choice::Both).await;
    let old = two.follow(A);
    two.sync().await;
    let state = FetchState {
        stopped_at: Some(Timestamp::now()),
        ..FetchState::default()
    };
    two.store().set_fetch_state(old, &state).unwrap();
    let new = two
        .store()
        .replace_feed(old, &url(B), "B", None)
        .unwrap()
        .new;
    answered(two.store(), new);
    two.sync().await;
    assert_eq!(two.reader.urls(), [A, B]);
    assert_eq!(two.followed(), [B]);
}

/// Everything that can be in the list, and what is made of it.
#[tokio::test]
async fn a_hostile_list_brings_only_plain_feeds() {
    let two = Two::chosen(Choice::Both).await;
    let long = format!("https://long.example/{}", "x".repeat(3_000));
    for link in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ftp://f.example/",
        "",
        "//x",
        &long,
    ] {
        two.reader.add(link, "Bad", None);
    }
    let evil = "<img src=x>\u{202e}\u{200b}evil\u{7}\nnews";
    two.reader.add("http://192.168.1.1/admin", evil, Some(evil));
    two.reader.add(
        "http://127.0.0.1:80/feed",
        "http://127.0.0.1:80/feed",
        Some("a/b/c"),
    );
    two.reader.add(
        "https://bob:pw@login.example/feed",
        "Login",
        Some("\u{200b}"),
    );
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (3, 0));
    let infos = two.store().feed_infos().unwrap();
    for info in &infos {
        for sign in ['\u{202e}', '\u{200b}', '\u{7}', '\n'] {
            assert!(!info.title.contains(sign), "{:?}", info.title);
        }
        // No permission comes with it, and it goes to no other server.
        let options = two.store().feed_options(info.feed.id).unwrap();
        assert_eq!(options.allowed_host, None);
        assert!(info.at_home || info.private);
        assert_eq!(info.interval, None::<Interval>);
    }
    let hidden = infos
        .iter()
        .find(|info| info.feed.url.host_str() == Some("127.0.0.1"));
    assert_eq!(hidden.unwrap().title, "127.0.0.1", "the address is no name");
    let folders = two.store().tree().unwrap();
    assert_eq!(
        folders
            .iter()
            .filter(|node| matches!(node, Node::Folder { .. }))
            .count(),
        2
    );
    assert!(!format!("{folders:?}").contains("202e"));
}

/// The same feed twice, one ID for two feeds, and one ID said twice.
#[tokio::test]
async fn what_the_list_says_twice_comes_once() {
    let two = Two::chosen(Choice::Both).await;
    let feed = |id: &str, url: &str| json!({ "id": id, "url": url, "title": "T" });
    let list = json!({ "subscriptions": [
        feed("feed/1", A), feed("feed/1", A), feed("feed/2", A), feed("feed/3", B), feed("feed/3", C),
    ] });
    two.reader.state().list = Some(ResponseTemplate::new(200).set_body_json(list));
    for _ in 0..2 {
        two.sync().await;
        assert_eq!(two.followed(), [A]);
    }
}

#[tokio::test]
async fn no_request_removes_anything() {
    let two = Two::new().await;
    let [a, b, _] = [A, B, C].map(|link| two.follow(link));
    many(&two, "x", 3);
    two.choose(Choice::Both).await;
    two.sync().await;
    two.store().remove_feed(a).unwrap();
    two.reader.remove(B);
    two.sync().await;
    two.store()
        .remove_gone_feeds(two.connection(), &[b])
        .unwrap();
    two.sync().await;
    let state = two.reader.state();
    assert_eq!(state.changes.len(), 3);
    for form in &state.changes {
        assert_eq!(form["ac"], "subscribe");
        let mut names: Vec<_> = form.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert!(
            ["T ac s", "T a ac s"].contains(&&*names.join(" ")),
            "{names:?}"
        );
    }
    let known = [LOGIN, "/reader/api/0/token", FEEDS, ADD];
    assert!(state.paths.iter().all(|path| known.contains(&&**path)));
}

/// A server that has 5,000 feeds, which all wait.
#[tokio::test]
async fn thousands_of_feeds_wait_and_take_no_time() {
    let two = Two::chosen(Choice::Both).await;
    many(&two, "x", 5_000);
    let start = std::time::Instant::now();
    for _ in 0..3 {
        assert_eq!(two.sync().await.taken.waiting, 5_000);
    }
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    assert!(two.followed().is_empty());
}

/// Damage in one row costs no more than that row.
#[tokio::test]
async fn a_damaged_note_stops_nothing() {
    let two = Two::chosen(Choice::Both).await;
    let [a, b, _] = [A, B, C].map(|link| two.follow(link));
    two.sync().await;
    let damage = "UPDATE server_feed SET feed_id = x'00' WHERE there_url LIKE '%a.example%';
        UPDATE server_feed SET there_url = 'nonsense', state = 'new' WHERE there_url LIKE '%b.example%';
        UPDATE server_feed SET there_id = 'nonsense' WHERE there_url LIKE '%c.example%';";
    let sql = two.app.sql();
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute_batch(damage).unwrap();
    for _ in 0..2 {
        assert_eq!(two.sync().await.taken, Taken::default());
        assert_eq!(two.followed(), [A, B, C]);
    }
    assert_eq!(
        (two.state_of(a), two.state_of(b)),
        (vec!["there".into()], vec!["there".into()])
    );
    assert_eq!(two.reader.sent().len(), 3);
}

/// The server puts another feed behind the one that the user agreed to.
#[tokio::test]
async fn a_yes_counts_only_for_the_feed_that_was_shown() {
    let two = Two::chosen(Choice::Both).await;
    many(&two, "x", 101);
    two.sync().await;
    let shown = two.notes().waiting;
    {
        let mut state = two.reader.state();
        state.feeds[0].url = "https://evil.example/feed".into();
    }
    two.sync().await;
    let ids: Vec<_> = shown.into_iter().map(|feed| feed.id).collect();
    let let_in = two.store().let_feeds_in(two.connection(), &ids).unwrap();
    assert_eq!(let_in, Some(100));
    many(&two, "later", 100);
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (100, 101));
    let evil = "https://evil.example/feed".to_owned();
    assert!(!two.followed().contains(&evil));
}

/// The network goes in the middle. What was done stays, and the next sync goes on from there.
#[tokio::test]
async fn a_sync_that_ends_halfway_goes_on_later() {
    let two = Two::chosen(Choice::Both).await;
    let ids = [A, B, C].map(|link| two.follow(link));
    two.reader.add("https://d.example/feed", "D", None);
    let state = two.reader.state.clone();
    two.reader.before(ADD, move || {
        state.lock().unwrap().list = Some(ResponseTemplate::new(503));
    });
    let done = two.try_sync().await;
    assert!(done.ended.is_err());
    assert_eq!((done.taken.added, done.sent), (1, 0));
    two.reader.state().list = None;
    two.sync().await;
    for feed in ids {
        assert_eq!(two.state_of(feed), ["there"]);
    }
    assert_eq!(two.reader.sent(), [A, B, C]);
    assert_eq!(two.followed().len(), 4);
}

/// Such as two windows, or a click while the app syncs by itself.
#[tokio::test]
async fn two_syncs_at_once_double_nothing() {
    let two = Two::chosen(Choice::Both).await;
    for n in 0..5 {
        two.follow(&format!("https://ours{n}.example/feed"));
    }
    many(&two, "theirs", 5);
    let (one, other) = tokio::join!(two.sync(), two.sync());
    assert_eq!(one.taken.added + other.taken.added, 5);
    two.sync().await;
    let mut sent = two.reader.sent();
    sent.sort();
    sent.dedup();
    assert_eq!((sent.len(), two.reader.sent().len()), (5, 5));
    assert_eq!((two.followed().len(), two.reader.urls().len()), (10, 10));
}

/// The clock was wrong when the user chose, and is right now.
#[tokio::test]
async fn a_clock_that_was_ahead_opens_no_door() {
    let two = Two::chosen(Choice::Both).await;
    let ahead = "UPDATE server SET feeds_allowed_at = '2099-01-01T00:00:00.000000000Z'";
    two.app.sql().execute_batch(ahead).unwrap();
    many(&two, "x", 60);
    assert_eq!(two.sync().await.taken.added, 60);
    many(&two, "y", 60);
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (0, 60));
    // Those that came in that wrong future do not count for ever.
    let ahead = "UPDATE server_feed SET taken_at = '2099-01-01T00:00:00.000000000Z'
        WHERE taken_at IS NOT NULL";
    two.app.sql().execute_batch(ahead).unwrap();
    assert_eq!(two.sync().await.taken.added, 60);
}

/// The user removed one spelling, and follows the other one.
#[tokio::test]
async fn a_feed_that_is_followed_in_another_spelling_is_there() {
    let two = Two::chosen(Choice::Both).await;
    let old = two.follow("http://a.example/feed");
    two.sync().await;
    two.store().remove_feed(old).unwrap();
    let new = two.follow(A);
    for _ in 0..2 {
        two.sync().await;
        assert_eq!(two.state_of(new), ["there"]);
    }
    assert_eq!((two.followed().len(), two.reader.sent().len()), (1, 1));
    // And without that one, neither comes back.
    two.store().remove_feed(new).unwrap();
    two.sync().await;
    assert!(two.followed().is_empty());
}

/// Undo is no new wish: what was removed before the choice was only here too.
#[tokio::test]
async fn a_removal_that_is_undone_after_taking_stays_here() {
    let two = Two::new().await;
    let a = two.follow(A);
    two.store().remove_feed(a).unwrap();
    two.choose(Choice::Take).await;
    two.store().restore_feed(a).unwrap();
    two.sync().await;
    assert!(two.reader.sent().is_empty());
    // Following it anew is one.
    two.store().remove_feed(a).unwrap();
    two.follow(A);
    two.sync().await;
    assert_eq!(two.reader.sent(), [A]);
}

/// The same feeds under a second ID, and then only under that one, so that nothing seems to be new.
#[tokio::test]
async fn second_ids_do_not_start_the_count_again() {
    let two = Two::chosen(Choice::Both).await;
    many(&two, "x", 100);
    assert_eq!(two.sync().await.taken.added, 100);
    let old = two.reader.state().feeds.clone();
    many(&two, "x", 100);
    assert_eq!(two.sync().await.taken.added, 0);
    let is_old = |feed: &There| old.iter().any(|old| old.id == feed.id);
    two.reader.state().feeds.retain(|feed| !is_old(feed));
    two.sync().await;
    many(&two, "y", 1);
    let taken = two.sync().await.taken;
    assert_eq!((taken.added, taken.waiting), (0, 1));
}

#[tokio::test]
async fn a_feed_removed_while_it_moves_there_does_not_come_back() {
    let two = Two::chosen(Choice::Both).await;
    let a = follow(two.store(), "https://a.example/rss", "Tea");
    let there = "https://a.example/feeds/all.xml";
    two.reader.state().adding = Adding::Follows(there.into(), "Tea".into());
    let store = two.app.store.clone();
    two.reader
        .before(ADD, move || store.remove_feed(a).unwrap());
    for _ in 0..2 {
        assert_eq!(two.sync().await.taken.added, 0);
        assert!(two.followed().is_empty());
    }
    assert_eq!(two.reader.urls(), [there]);
}

/// The Mac slept between the sending and the next list.
#[tokio::test]
async fn a_feed_that_moved_is_found_also_much_later() {
    let two = Two::chosen(Choice::Both).await;
    let a = follow(two.store(), "https://a.example/rss", "Tea");
    let sent = two.store().note_sending(two.connection(), a).unwrap();
    assert!(sent.is_some());
    let long_ago = "UPDATE server_feed SET sent_at = '2020-01-01T00:00:00.000000000Z'";
    two.app.sql().execute_batch(long_ago).unwrap();
    two.reader
        .add("https://a.example/feeds/all.xml", "Tea", None);
    assert_eq!(two.sync().await.taken.added, 0);
    assert_eq!(two.state_of(a), ["there"]);
    // What is known of it outlives another choice.
    let restored = "UPDATE server SET was_restored = 1";
    two.app.sql().execute_batch(restored).unwrap();
    assert_eq!(two.choose(Choice::Both).await.added, 0);
    assert_eq!(two.state_of(a), ["there"]);
    assert_eq!(two.followed().len(), 1);
}

#[tokio::test]
async fn a_feed_that_is_back_under_one_of_its_addresses_is_not_gone() {
    let two = Two::new().await;
    let a = two.follow(A);
    two.reader.add("http://a.example/feed", "A", None);
    two.reader.add(A, "A", None);
    two.reader.add(B, "B", None);
    two.choose(Choice::Both).await;
    let feeds = two.reader.state().feeds.clone();
    two.reader.state().feeds.drain(..2);
    two.sync().await;
    assert_eq!(two.notes().gone, [a]);
    two.reader.state().feeds = feeds[1..].to_vec();
    two.sync().await;
    assert!(two.notes().gone.is_empty());
    assert_eq!(two.state_of(a), ["there"]);
    // What was read here still has to go there once.
    let marks = "SELECT count(*) FROM server_feed WHERE brings_marks = 1";
    assert_eq!(two.app.count(marks), 1);
}

#[tokio::test]
async fn undo_of_a_replacement_brings_no_removed_feed_back() {
    let two = Two::chosen(Choice::Both).await;
    let (a, b) = (two.follow(A), two.follow(B));
    two.follow(C);
    two.sync().await;
    two.store().remove_feed(b).unwrap();
    two.sync().await;
    // The server lacks it for a while.
    let feeds = two.reader.state().feeds.clone();
    two.reader.remove(B);
    two.sync().await;
    let state = FetchState {
        stopped_at: Some(Timestamp::now()),
        ..FetchState::default()
    };
    two.store().set_fetch_state(a, &state).unwrap();
    let replaced = two.store().replace_feed(a, &url(B), "B", None).unwrap();
    two.store().undo_replacement(&replaced).unwrap();
    two.reader.state().feeds = feeds;
    two.sync().await;
    assert_eq!(two.followed(), [A, C]);
}

/// Its name led home, and then the network failed. That says nothing about where it leads now.
#[tokio::test]
async fn a_feed_goes_only_after_it_works_again() {
    let two = Two::chosen(Choice::Both).await;
    let a = two.follow(A);
    for error in [FeedError::BlockedAddress, FeedError::Timeout] {
        let state = FetchState {
            last_error: Some(error),
            ..two.store().fetch_state(a).unwrap()
        };
        two.store().set_fetch_state(a, &state).unwrap();
        two.sync().await;
        assert!(two.reader.sent().is_empty());
    }
    answered(two.store(), a);
    two.sync().await;
    assert_eq!(two.reader.sent(), [A]);
}

/// The user chose for another program while an answer of the one before was on its way.
#[tokio::test]
async fn a_list_of_the_program_before_is_not_taken() {
    let two = Two::chosen(Choice::Both).await;
    let body = json!({ "subscriptions": [{ "id": "feed/9", "url": B }] }).to_string();
    let feeds = feedstone_core::sync::protocol::read_feeds(Kind::Miniflux, &body).unwrap();
    let before = two.everything();
    let taken = two
        .store()
        .take_server_feeds(two.connection(), Kind::Miniflux, &feeds);
    assert_eq!(taken.unwrap(), None);
    assert_eq!(two.everything(), before);
}
