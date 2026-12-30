//! Read and saved in both directions, with a made-up server on this computer that can misbehave in many ways.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use feedstone_core::store::{
    FetchState, FirstChoice, ListId, NewItem, ServerStars, Store, StoreError, Taken,
};
use feedstone_core::sync::connect::{Session, SyncError};
use feedstone_core::sync::run::MarkSync;
use serde_json::{Value, json};
use url::form_urlencoded;
use uuid::Uuid;
use wiremock::{MockServer, Request, ResponseTemplate};

use crate::common::{all, item, serving, url};

use super::connect::{App, FEEDS, FRESHRSS, LOGIN, PASSWORD};

const IDS: &str = "/reader/api/0/stream/items/ids";
const ITEMS: &str = "/reader/api/0/stream/items/contents";
const EDIT: &str = "/reader/api/0/edit-tag";
const TOKEN: &str = "/reader/api/0/token";
const ALL: &str = "user/-/state/com.google/reading-list";
const READ: &str = "user/-/state/com.google/read";
const STARRED: &str = "user/-/state/com.google/starred";

const A: &str = "https://a.example/feed";
const B: &str = "https://b.example/feed";

/// An article there.
#[derive(Clone, Debug)]
struct Entry {
    feed: String,
    link: String,
    title: String,
    published: Option<i64>,
    is_read: bool,
    is_saved: bool,
    /// What its feed wrote as its categories.
    forged: Vec<String>,
}

#[derive(Clone, Debug)]
struct Feed {
    id: String,
    url: String,
    title: String,
    /// `None` for a version of FreshRSS that does not tell it.
    place: Option<&'static str>,
}

/// What the server does with changes.
#[derive(Clone, Default)]
enum Changing {
    #[default]
    Works,
    /// It says `OK` and does nothing.
    Forgets,
    /// It does it, and the answer never arrives.
    LosesAnswer,
    /// It answers so and does nothing, when one of these is among them.
    Fails(u16, HashSet<i64>),
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    feeds: Vec<Feed>,
    entries: BTreeMap<i64, Entry>,
    last_id: i64,
    changing: Changing,
    /// What the answer to the list of unread, starred or all articles is instead.
    unread: Option<String>,
    starred: Option<String>,
    newest: Option<String>,
    /// The forms of all changes: the mark, whether it is set, and the articles.
    changes: Vec<(String, bool, Vec<i64>)>,
    asked: Vec<i64>,
    paths: Vec<String>,
    /// Happens before the next answer to this path is sent, after the server did it.
    after: Option<(&'static str, Hook)>,
    /// Counts down with each request. At 0 nothing is answered any more.
    ends_after: Option<usize>,
}

impl State {
    fn feed(&mut self, link: &str) -> String {
        let id = format!("feed/{}", self.feeds.len() + 1);
        self.feeds.push(Feed {
            id: id.clone(),
            url: link.into(),
            title: format!("Feed at {link}"),
            place: Some("main"),
        });
        id
    }

    fn entry(&mut self, feed: &str, name: &str) -> i64 {
        let feed = self.feeds.iter().find(|one| one.url == feed).unwrap();
        self.last_id += 1;
        let entry = Entry {
            feed: feed.id.clone(),
            link: format!("https://news.example/{name}"),
            title: name.into(),
            published: None,
            is_read: false,
            is_saved: false,
            forged: vec![],
        };
        self.entries.insert(self.last_id, entry);
        self.last_id
    }

    fn feeds_answer(&self) -> Value {
        let feeds = self.feeds.iter().map(|feed| {
            let mut one = json!({ "id": feed.id, "url": feed.url, "title": feed.title,
                "categories": [] });
            if let Some(place) = feed.place {
                one["frss:priority"] = place.into();
            }
            one
        });
        json!({ "subscriptions": feeds.collect::<Vec<_>>() })
    }

    /// As FreshRSS does it: a feed that is shown only in its own place is in no list but that of the stars.
    fn is_in_main(&self, entry: &Entry) -> bool {
        let feed = self.feeds.iter().find(|feed| feed.id == entry.feed);
        feed.is_some_and(|feed| feed.place != Some("feed"))
    }

    fn ids(&self, query: &BTreeMap<String, String>) -> String {
        let (is_starred, is_unread) = (query["s"] == STARRED, query.contains_key("xt"));
        let instead = match (is_starred, is_unread) {
            (true, _) => &self.starred,
            (_, true) => &self.unread,
            _ => &self.newest,
        };
        if let Some(instead) = instead {
            return instead.clone();
        }
        let has = |entry: &&Entry| match is_starred {
            true => entry.is_saved,
            false => self.is_in_main(entry) && !(is_unread && entry.is_read),
        };
        let found = self.entries.iter().rev().filter(|(_, entry)| has(entry));
        page(found.map(|(id, _)| *id))
    }

    fn items(&mut self, ids: Vec<i64>) -> Value {
        let found = ids.iter().filter_map(|id| {
            let entry = self.entries.get(id)?;
            let mut categories = vec![ALL.to_owned()];
            categories.extend(entry.is_read.then(|| READ.to_owned()));
            categories.extend(entry.is_saved.then(|| STARRED.to_owned()));
            categories.extend(entry.forged.iter().cloned());
            Some(json!({
                "id": format!("tag:google.com,2005:reader/item/{id:016x}"),
                "title": entry.title,
                "published": entry.published,
                "canonical": [{ "href": entry.link }],
                "categories": categories,
                "origin": { "streamId": entry.feed },
                "summary": { "content": "<p>SECRETTEXT of the server</p>" },
            }))
        });
        let found: Vec<_> = found.collect();
        self.asked.extend(ids);
        json!({ "id": ALL, "items": found })
    }

    fn change(&mut self, form: &[(String, String)]) -> ResponseTemplate {
        let ids = form.iter().filter(|(key, _)| key == "i");
        let ids: Vec<i64> = ids.map(|(_, id)| id.parse().unwrap()).collect();
        let (key, mark) = form
            .iter()
            .find(|(key, _)| key == "a" || key == "r")
            .unwrap();
        let is_set = key == "a";
        assert!([READ, STARRED].contains(&&**mark), "{mark}");
        self.changes.push((mark.clone(), is_set, ids.clone()));
        let ok = ResponseTemplate::new(200).set_body_string("OK");
        match &self.changing {
            Changing::Works | Changing::LosesAnswer => {}
            Changing::Forgets => return ok,
            Changing::Fails(status, bad) if ids.iter().any(|id| bad.contains(id)) => {
                return ResponseTemplate::new(*status);
            }
            Changing::Fails(..) => {}
        }
        for id in &ids {
            if let Some(entry) = self.entries.get_mut(id) {
                match &**mark {
                    READ => entry.is_read = is_set,
                    _ => entry.is_saved = is_set,
                }
            }
        }
        match self.changing {
            Changing::LosesAnswer => ResponseTemplate::new(503),
            _ => ok,
        }
    }
}

fn page(ids: impl IntoIterator<Item = i64>) -> String {
    let refs = ids.into_iter().map(|id| json!({ "id": id.to_string() }));
    json!({ "itemRefs": refs.collect::<Vec<_>>() }).to_string()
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
            let form = || form_urlencoded::parse(&request.body).into_owned();
            let (answer, after) = {
                let mut state = there.lock().unwrap();
                state.paths.push(at.clone());
                if let Some(left) = &mut state.ends_after {
                    if *left == 0 {
                        return ResponseTemplate::new(503);
                    }
                    *left -= 1;
                }
                let text = |text: String| ResponseTemplate::new(200).set_body_string(text);
                let answer = match &*at {
                    LOGIN => text(FRESHRSS.into()),
                    TOKEN => text("token".into()),
                    FEEDS => text(state.feeds_answer().to_string()),
                    IDS => text(state.ids(&request.url.query_pairs().into_owned().collect())),
                    ITEMS => {
                        let ids = form().filter(|(key, _)| key == "i");
                        let ids = ids.map(|(_, id)| id.parse().unwrap()).collect();
                        text(state.items(ids).to_string())
                    }
                    EDIT => state.change(&form().collect::<Vec<_>>()),
                    // It adds no feed.
                    _ => ResponseTemplate::new(400),
                };
                let is_meant = state.after.as_ref().is_some_and(|(path, _)| *path == at);
                (answer, is_meant.then(|| state.after.take()).flatten())
            };
            if let Some((_, happens)) = after {
                happens();
            }
            answer
        };
        Reader {
            server: serving(answer).await,
            state,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn entry(&self, feed: &str, name: &str) -> i64 {
        self.state().entry(feed, name)
    }

    fn set(&self, id: i64, change: impl FnOnce(&mut Entry)) {
        change(self.state().entries.get_mut(&id).unwrap());
    }

    /// Whether an article is read, and whether it is saved.
    fn marks(&self, id: i64) -> (bool, bool) {
        let entry = &self.state().entries[&id];
        (entry.is_read, entry.is_saved)
    }

    /// All changes since the last call.
    fn changes(&self) -> Vec<(&'static str, bool, Vec<i64>)> {
        let changes = std::mem::take(&mut self.state().changes);
        let changes = changes.into_iter().map(|(mark, is_set, ids)| {
            let mark = if mark == READ { "read" } else { "saved" };
            (mark, is_set, ids)
        });
        changes.collect()
    }

    /// The articles that were asked for since the last call.
    fn asked(&self) -> Vec<i64> {
        std::mem::take(&mut self.state().asked)
    }

    fn after(&self, path: &'static str, happens: impl FnOnce() + Send + 'static) {
        self.state().after = Some((path, Box::new(happens)));
    }
}

fn follow(store: &Store, link: &str) -> Uuid {
    let feed = store.add_feed(&url(link), "Ours", None).unwrap();
    let state = FetchState {
        interval: Some(Duration::from_secs(3_600)),
        ..FetchState::default()
    };
    store.set_fetch_state(feed, &state).unwrap();
    feed
}

/// One computer with the app.
struct Computer {
    app: App,
    a: Uuid,
    b: Uuid,
}

impl Computer {
    /// Follows both feeds. The user has not chosen yet.
    async fn new(reader: &Reader) -> Computer {
        let app = App::new();
        app.connect(&reader.server.uri(), PASSWORD).await.unwrap();
        let [a, b] = [A, B].map(|link| follow(&app.store, link));
        Computer { app, a, b }
    }

    async fn chosen(reader: &Reader, choice: FirstChoice) -> Computer {
        let one = Computer::new(reader).await;
        one.choose(choice).await;
        one
    }

    async fn choose(&self, choice: FirstChoice) -> Taken {
        let session = self.app.connections.open_to_choose(&*self.app.secrets);
        session.unwrap().choose(choice, 0).await.unwrap()
    }

    fn open(&self) -> Result<Session, SyncError> {
        self.app.connections.open(&*self.app.secrets)
    }

    fn store(&self) -> &Store {
        &self.app.store
    }

    async fn try_sync(&self) -> MarkSync {
        let session = self.open().unwrap();
        session.start_sync().await;
        let feeds = session.sync_feeds().await;
        if feeds.ended.is_err() {
            return MarkSync {
                taken: 0,
                sent: 0,
                is_more: false,
                ended: feeds.ended,
            };
        }
        session.sync_marks().await
    }

    async fn sync(&self) -> MarkSync {
        let done = self.try_sync().await;
        assert!(done.ended.is_ok(), "{done:?}");
        done
    }

    fn save(&self, item: NewItem) -> Uuid {
        let mut saved = self.store().save_items(vec![item], None).unwrap();
        match saved.remove(0) {
            feedstone_core::store::Saved::Created(id)
            | feedstone_core::store::Saved::Updated(id)
            | feedstone_core::store::Saved::Unchanged(id) => id,
            feedstone_core::store::Saved::LeftOut => panic!("within the limits"),
        }
    }

    /// The same article as `Reader::entry` makes.
    fn article(&self, feed: Uuid, name: &str) -> Uuid {
        self.save(item(feed, name))
    }

    /// Whether it is read, and whether it is saved.
    fn marks(&self, article: Uuid) -> (bool, bool) {
        self.state("read_at", article, "saved_at")
    }

    fn is_done(&self, article: Uuid) -> bool {
        self.state("done_at", article, "done_at").0
    }

    /// Two states of the story of an article.
    fn state(&self, first: &str, article: Uuid, second: &str) -> (bool, bool) {
        let sql = format!(
            "SELECT {first} IS NOT NULL, {second} IS NOT NULL
             FROM article JOIN item_state ON article_id = ifnull(lead_id, article.id)
             WHERE article.id = ?1 AND deleted_at IS NULL"
        );
        let sql = self.app.sql().query_row(&sql, [article.as_bytes()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        });
        sql.unwrap_or_default()
    }

    fn stars(&self) -> ServerStars {
        self.store().server_stars().unwrap().unwrap()
    }

    fn connection(&self) -> Uuid {
        self.app.server().unwrap().id
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.app
            .sql()
            .query_row(&sql, [], |row| row.get(0))
            .unwrap()
    }

    fn number(&self, column: &str) -> i64 {
        let sql = format!("SELECT {column} FROM server");
        self.app
            .sql()
            .query_row(&sql, [], |row| row.get(0))
            .unwrap()
    }

    fn run(&self, sql: &str) {
        self.app.sql().execute_batch(sql).unwrap();
    }

    /// Lets the wait of each change end that did not succeed.
    fn a_day_later(&self) {
        self.run(
            "UPDATE server_change SET next_at = '2020-01-01T00:00:00.000000000Z'
                 WHERE next_at IS NOT NULL;
             UPDATE server_item SET asked_at = '2020-01-01T00:00:00.000000000Z'",
        );
    }

    fn restart(self) -> Computer {
        let Computer { app, a, b } = self;
        let app = app.restart();
        Computer { app, a, b }
    }
}

/// A server with both feeds, and one computer on which the user chose.
async fn both() -> (Reader, Computer) {
    let reader = Reader::new().await;
    for link in [A, B] {
        reader.state().feed(link);
    }
    let one = Computer::chosen(&reader, FirstChoice::Both).await;
    (reader, one)
}

/// With one article on both sides, which both know, in the feed `A`.
async fn with_one() -> (Reader, Computer, i64, Uuid) {
    let (reader, one) = both().await;
    let id = reader.entry(A, "one");
    let article = one.article(one.a, "one");
    one.sync().await;
    (reader, one, id, article)
}

#[tokio::test]
async fn what_is_read_and_saved_goes_both_ways() {
    let (reader, one) = both().await;
    let there = ["one", "two", "three", "four"].map(|name| reader.entry(A, name));
    let here = ["one", "two", "three", "four"].map(|name| one.article(one.a, name));
    reader.set(there[0], |entry| entry.is_read = true);
    reader.set(there[1], |entry| entry.is_saved = true);
    one.store().mark_read(here[2]).unwrap();
    one.store().set_saved(here[3], true).unwrap();
    let done = one.sync().await;
    assert_eq!((done.taken, done.sent, done.is_more), (2, 2, false));
    assert_eq!(one.marks(here[0]), (true, false));
    assert_eq!(one.marks(here[1]), (false, true));
    assert_eq!(reader.marks(there[2]), (true, false));
    assert_eq!(reader.marks(there[3]), (false, true));

    // Back again, on the other side each.
    one.sync().await;
    one.store().set_saved(here[1], false).unwrap();
    reader.set(there[2], |entry| entry.is_read = false);
    reader.set(there[3], |entry| entry.is_saved = false);
    let done = one.sync().await;
    assert_eq!((done.taken, done.sent), (2, 1));
    assert_eq!(reader.marks(there[1]), (false, false));
    assert_eq!(one.marks(here[2]), (false, false));
    assert_eq!(one.marks(here[3]), (false, false));

    // Then all is quiet.
    one.sync().await;
    assert_eq!(one.count("server_change"), 0);
    reader.changes();
    reader.asked();
    let done = one.sync().await;
    assert_eq!((done.taken, done.sent), (0, 0));
    assert!(reader.changes().is_empty());
    // Only the question whether it was restored.
    assert_eq!(reader.asked().len(), 1);
}

#[tokio::test]
async fn done_is_read_there_and_unread_there_never_takes_done() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_done(article, true).unwrap();
    one.sync().await;
    assert_eq!(reader.marks(id), (true, false));
    one.sync().await;
    // As FreshRSS can do it after an edit.
    reader.set(id, |entry| entry.is_read = false);
    one.sync().await;
    assert!(one.is_done(article));
    assert_eq!(one.count("server_change"), 0);
    one.sync().await;
    assert_eq!(reader.marks(id), (false, false));
}

/// Opening it says what the user wants, though it was read here already.
#[tokio::test]
async fn opening_it_again_tells_the_server() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_done(article, true).unwrap();
    one.sync().await;
    one.sync().await;
    reader.set(id, |entry| entry.is_read = false);
    one.sync().await;
    one.store().mark_read(article).unwrap();
    one.sync().await;
    assert_eq!(reader.marks(id), (true, false));
}

#[tokio::test]
async fn done_all_and_its_undo_reach_the_server() {
    let (reader, one) = both().await;
    let there = ["one", "two", "three"].map(|name| reader.entry(A, name));
    let here = ["one", "two", "three"].map(|name| one.article(one.a, name));
    one.sync().await;
    one.store().mark_read(here[0]).unwrap();
    one.sync().await;
    one.sync().await;
    reader.changes();
    let (at, count) = one.store().done_all(ListId::Feed(one.a), None).unwrap();
    assert_eq!((count, one.count("server_change")), (3, 2));
    one.sync().await;
    assert!(there.iter().all(|id| reader.marks(*id).0));
    assert_eq!(reader.changes(), [("read", true, there[1..].to_vec())]);
    one.store().undo_done_all(at).unwrap();
    one.sync().await;
    // What was read before stays so.
    assert_eq!(there.map(|id| reader.marks(id).0), [true, false, false]);
}

#[tokio::test]
async fn an_undo_before_the_sync_sends_nothing() {
    let (reader, one, id, article) = with_one().await;
    let store = one.store();
    store.set_saved(article, true).unwrap();
    store.set_saved(article, false).unwrap();
    let (at, _) = store.done_all(ListId::Feed(one.a), None).unwrap();
    store.undo_done_all(at).unwrap();
    assert_eq!(one.count("server_change"), 0);
    one.sync().await;
    assert!(reader.changes().is_empty());

    // What waited before is back.
    store.set_saved(article, true).unwrap();
    reader.state().changing = Changing::LosesAnswer;
    assert!(one.try_sync().await.ended.is_err());
    reader.state().changing = Changing::Works;
    store.set_saved(article, false).unwrap();
    store.set_saved(article, true).unwrap();
    assert_eq!(one.count("server_change"), 1);
    one.sync().await;
    one.sync().await;
    assert_eq!(
        (reader.marks(id), one.marks(article)),
        ((false, true), (false, true))
    );
    assert_eq!(one.count("server_change"), 0);
}

/// "Saved" takes the place of the older change and is sent.
#[tokio::test]
async fn saved_again_after_a_lost_answer_stays_saved() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    one.sync().await;
    one.store().set_saved(article, false).unwrap();
    reader.state().changing = Changing::LosesAnswer;
    assert!(one.try_sync().await.ended.is_err());
    assert_eq!(reader.marks(id), (false, false));
    let one = one.restart();
    one.store().set_saved(article, true).unwrap();
    reader.state().changing = Changing::Works;
    for _ in 0..3 {
        one.sync().await;
        assert_eq!(reader.marks(id), (false, true));
        assert_eq!(one.marks(article), (false, true));
    }
    assert!(one.stars().lost.is_empty());
}

#[tokio::test]
async fn a_mark_of_ours_is_judged_in_the_next_sync() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    assert_eq!(one.sync().await.sent, 1);
    assert_eq!(
        one.count("server_change WHERE sent = 1 AND failures = 0"),
        1
    );
    assert_eq!(reader.changes().len(), 1);
    // The next one sees it, and sends nothing again.
    assert_eq!(one.sync().await.sent, 0);
    assert_eq!(one.count("server_change"), 0);
    // The other side takes it away before we saw it: that is not known, so it is sent again, as the last click.
    one.store().set_saved(article, false).unwrap();
    one.sync().await;
    reader.set(id, |entry| entry.is_saved = true);
    one.sync().await;
    one.sync().await;
    assert_eq!(
        (reader.marks(id), one.marks(article)),
        ((false, false), (false, false))
    );
}

/// It is tried again at once, then once a day, and given up after 90 days.
#[tokio::test]
async fn a_change_that_never_succeeds_is_tried_once_a_day_and_given_up() {
    let (reader, one, _, article) = with_one().await;
    reader.state().changing = Changing::Forgets;
    one.store().set_saved(article, true).unwrap();
    for _ in 0..5 {
        one.sync().await;
    }
    assert_eq!(reader.changes().len(), 2);
    one.a_day_later();
    for _ in 0..3 {
        one.sync().await;
    }
    assert_eq!(reader.changes().len(), 1);
    assert_eq!(one.number("changes_given_up"), 0);
    let old = "UPDATE server_change SET changed_at = '2020-01-01T00:00:00.000000000Z'";
    one.run(old);
    one.sync().await;
    assert_eq!(
        (one.count("server_change"), one.number("changes_given_up")),
        (0, 1)
    );
    // Here nothing changes for that, also when the server says "no star" again and again.
    one.sync().await;
    assert_eq!(one.marks(article), (false, true));
}

#[tokio::test]
async fn one_bad_article_holds_up_no_other() {
    let (reader, one) = both().await;
    let names: Vec<_> = (0..40).map(|n| format!("n{n}")).collect();
    let there: Vec<_> = names.iter().map(|name| reader.entry(A, name)).collect();
    let here: Vec<_> = names.iter().map(|name| one.article(one.a, name)).collect();
    one.sync().await;
    for article in &here {
        one.store().mark_read(*article).unwrap();
    }
    let bad = there[17];
    reader.state().changing = Changing::Fails(500, HashSet::from([bad]));
    one.sync().await;
    for id in &there {
        assert_eq!(reader.marks(*id).0, *id != bad);
    }
    one.sync().await;
    assert_eq!(one.count("server_change"), 1);
    // A server that wants to be left alone is.
    reader.changes();
    one.a_day_later();
    reader.state().changing = Changing::Fails(429, HashSet::from([bad]));
    assert!(one.try_sync().await.ended.is_err());
    assert_eq!(reader.changes().len(), 1);
}

#[tokio::test]
async fn a_click_during_a_sync_is_kept() {
    for path in [FEEDS, IDS, ITEMS, EDIT] {
        let (reader, one, id, article) = with_one().await;
        one.store().set_saved(article, true).unwrap();
        one.sync().await;
        one.sync().await;
        // The server takes the star away, and a click is on its way too.
        reader.set(id, |entry| entry.is_saved = false);
        one.store().mark_read(article).unwrap();
        let store = one.app.store.clone();
        reader.after(path, move || {
            store.set_saved(article, false).unwrap();
            store.set_saved(article, true).unwrap();
            store.set_done(article, true).unwrap();
        });
        one.sync().await;
        assert!(one.is_done(article), "{path}");
        for _ in 0..3 {
            one.sync().await;
        }
        let (here, there) = (one.marks(article), reader.marks(id));
        assert_eq!((here.1, true), (there.1, there.0), "{path}");
    }
}

/// The user takes it back while it is sent.
#[tokio::test]
async fn a_change_of_mind_during_a_sync_wins() {
    for path in [ITEMS, EDIT] {
        let (reader, one, id, article) = with_one().await;
        one.store().set_saved(article, true).unwrap();
        let store = one.app.store.clone();
        reader.after(path, move || store.set_saved(article, false).unwrap());
        for _ in 0..3 {
            one.sync().await;
            assert_eq!(one.marks(article), (false, false), "{path}");
        }
        assert_eq!(reader.marks(id), (false, false), "{path}");
        assert_eq!(one.count("server_change"), 0);
    }
}

#[tokio::test]
async fn a_story_that_splits_takes_no_star_from_the_server() {
    let (reader, one) = both().await;
    let there = [reader.entry(A, "story"), reader.entry(B, "story")];
    let here = [one.article(one.a, "story"), one.article(one.b, "story")];
    one.sync().await;
    assert_eq!(one.store().latest(10).unwrap().len(), 1, "one story");
    one.store().set_saved(here[0], true).unwrap();
    one.sync().await;
    one.sync().await;
    assert_eq!(there.map(|id| reader.marks(id).1), [true, true]);
    reader.changes();
    // The second feed moves its article to another page.
    let moved = NewItem {
        link: Some(url("https://news.example/other")),
        ..item(one.b, "story")
    };
    one.save(moved);
    assert_eq!(one.store().latest(10).unwrap().len(), 2, "two stories");
    let before = here.map(|article| one.marks(article));
    for _ in 0..3 {
        one.sync().await;
    }
    assert!(reader.changes().is_empty());
    assert_eq!(there.map(|id| reader.marks(id).1), [true, true]);
    assert_eq!(here.map(|article| one.marks(article)), before);
}

/// A hostile feed can join a story, but that sends nothing and marks nothing.
#[tokio::test]
async fn a_story_that_joins_sends_nothing() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.store().mark_read(article).unwrap();
    one.sync().await;
    one.sync().await;
    reader.changes();
    let other = reader.entry(B, "one");
    one.article(one.b, "one");
    assert_eq!(one.store().latest(10).unwrap().len(), 1, "one story");
    for _ in 0..3 {
        one.sync().await;
    }
    assert!(reader.changes().is_empty());
    assert_eq!(
        (reader.marks(id), reader.marks(other)),
        ((true, true), (false, false))
    );
    assert_eq!(one.marks(article), (true, true));
}

#[tokio::test]
async fn the_last_star_of_a_story_counts() {
    let (reader, one) = both().await;
    let there = [reader.entry(A, "story"), reader.entry(B, "story")];
    let here = one.article(one.a, "story");
    one.article(one.b, "story");
    one.sync().await;
    one.store().set_saved(here, true).unwrap();
    one.store().mark_read(here).unwrap();
    one.sync().await;
    one.sync().await;
    reader.set(there[0], |entry| {
        (entry.is_saved, entry.is_read) = (false, false)
    });
    one.sync().await;
    assert_eq!(one.marks(here), (true, true));
    reader.set(there[1], |entry| {
        (entry.is_saved, entry.is_read) = (false, false)
    });
    one.sync().await;
    assert_eq!(one.marks(here), (false, false));
    assert_eq!(one.stars().lost.len(), 1);
}

#[tokio::test]
async fn two_computers_come_to_rest() {
    let (reader, one) = both().await;
    let two = Computer::chosen(&reader, FirstChoice::Both).await;
    let ids = ["one", "two"].map(|name| reader.entry(A, name));
    let on_one = ["one", "two"].map(|name| one.article(one.a, name));
    let on_two = ["one", "two"].map(|name| two.article(two.a, name));
    one.sync().await;
    two.sync().await;
    one.store().set_done(on_one[0], true).unwrap();
    two.store().set_saved(on_two[1], true).unwrap();
    for _ in 0..3 {
        one.sync().await;
        two.sync().await;
    }
    // Done on one is only read on the other.
    assert!(two.marks(on_two[0]).0 && !two.is_done(on_two[0]));
    assert_eq!(one.marks(on_one[1]), (false, true));
    assert_eq!(
        ids.map(|id| reader.marks(id)),
        [(true, false), (false, true)]
    );
    // What one took is never sent on.
    assert_eq!(reader.changes().len(), 2);

    // Both change the same: the last to reach the server wins, and the star that went is listed.
    one.store().set_saved(on_one[1], false).unwrap();
    two.store().set_saved(on_two[1], false).unwrap();
    two.store().set_saved(on_two[1], true).unwrap();
    for _ in 0..3 {
        one.sync().await;
        two.sync().await;
    }
    assert_eq!(
        (one.marks(on_one[1]), two.marks(on_two[1])),
        ((false, false), (false, false))
    );
    assert_eq!(two.stars().lost.len(), 1);
}

#[tokio::test]
async fn undo_of_a_lost_star_reaches_the_server() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    one.sync().await;
    let saved = "SELECT saved_at FROM item_state WHERE saved_at IS NOT NULL";
    let when = || -> String {
        one.app
            .sql()
            .query_row(saved, [], |row| row.get(0))
            .unwrap()
    };
    let before = when();
    reader.set(id, |entry| entry.is_saved = false);
    assert_eq!(one.sync().await.taken, 1);
    let lost = one.stars().lost;
    assert_eq!(
        lost.iter().map(|star| star.article).collect::<Vec<_>>(),
        [article]
    );
    one.store().undo_lost_star(article).unwrap();
    assert_eq!((one.marks(article), when()), ((false, true), before));
    assert!(one.stars().lost.is_empty());
    assert!(matches!(
        one.store().undo_lost_star(article),
        Err(StoreError::NotFound)
    ));
    for _ in 0..2 {
        one.sync().await;
        assert_eq!(
            (reader.marks(id), one.marks(article)),
            ((false, true), (false, true))
        );
    }
}

/// Without a pair nothing is taken, and our change waits.
#[tokio::test]
async fn a_match_ends_when_a_second_article_fits() {
    let (reader, one, id, article) = with_one().await;
    reader.entry(B, "newer");
    // The same link and title under another ID.
    let twin = reader.entry(A, "one");
    reader.set(id, |entry| entry.is_saved = true);
    reader.set(twin, |entry| entry.is_read = true);
    one.sync().await;
    assert_eq!(one.marks(article), (false, false));
    one.store().mark_read(article).unwrap();
    one.sync().await;
    assert!(reader.changes().is_empty());
    assert_eq!(one.count("server_change"), 1);
    // It is gone, so the first is meant again.
    reader.state().entries.remove(&twin);
    one.a_day_later();
    for _ in 0..3 {
        one.sync().await;
    }
    assert_eq!(
        (reader.marks(id), one.marks(article)),
        ((true, true), (true, true))
    );
}

#[tokio::test]
async fn a_change_waits_until_the_server_has_the_article() {
    let (reader, one) = both().await;
    reader.entry(A, "before");
    one.sync().await;
    let article = one.article(one.a, "late");
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    assert!(reader.changes().is_empty());
    let id = reader.entry(A, "late");
    one.sync().await;
    assert_eq!(reader.marks(id), (false, true));
    one.sync().await;
    assert_eq!(
        (one.marks(article), one.count("server_change")),
        ((false, true), 0)
    );
}

/// Both sides loaded a corrected title, one after the other.
#[tokio::test]
async fn a_corrected_title_is_found_again() {
    let (reader, one, id, article) = with_one().await;
    reader.set(id, |entry| entry.title = "One, corrected".into());
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    assert!(!reader.marks(id).1);
    let mut corrected = item(one.a, "one");
    corrected.metadata.title.as_mut().unwrap().value = "One, corrected".into();
    assert_eq!(one.save(corrected), article);
    for _ in 0..2 {
        one.sync().await;
    }
    assert_eq!(
        (reader.marks(id), one.marks(article)),
        ((false, true), (false, true))
    );
}

#[tokio::test]
async fn a_feed_cannot_mark_its_own_articles() {
    let (reader, one) = both().await;
    let forged = [READ, STARRED].map(String::from).to_vec();
    let id = reader.entry(A, "one");
    reader.set(id, |entry| entry.forged = forged.clone());
    let article = one.article(one.a, "one");
    // A feed that is shown only in its own place is in no list of unread articles.
    reader.state().feeds[1].place = Some("feed");
    let aside = reader.entry(B, "two");
    reader.set(aside, |entry| {
        entry.forged = forged;
        entry.is_saved = true;
    });
    let other = one.article(one.b, "two");
    for _ in 0..3 {
        one.sync().await;
        assert_eq!(one.marks(article), (false, false));
        assert_eq!(one.marks(other), (false, true));
    }
    // An older version does not say where the feed is, but then its articles are in no list either.
    reader.state().feeds[1].place = None;
    let late = reader.entry(B, "three");
    reader.set(late, |entry| entry.is_read = true);
    let late = one.article(one.b, "three");
    one.sync().await;
    assert_eq!(
        (one.marks(other), one.marks(late)),
        ((false, true), (true, false))
    );
}

#[tokio::test]
async fn an_id_that_is_used_again_marks_nothing_else() {
    let (reader, one, id, article) = with_one().await;
    reader.entry(B, "newer");
    one.sync().await;
    let other = one.article(one.a, "other");
    one.store().set_saved(article, true).unwrap();
    // Another article is there now, though nobody noticed.
    let used_again = |entry: &mut Entry| {
        entry.link = "https://news.example/other".into();
        entry.title = "other".into();
    };
    reader.set(id, used_again);
    // The newest of the other feed is the same, so this is no restored server.
    for _ in 0..3 {
        one.sync().await;
    }
    assert_eq!(
        (reader.marks(id), one.marks(other)),
        ((false, false), (false, false))
    );
    assert_eq!(one.marks(article), (false, true));
}

/// `[]`, an error page, a list that is cut, and one that names nothing.
#[tokio::test]
async fn an_empty_server_removes_nothing() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.store().mark_read(article).unwrap();
    one.sync().await;
    one.sync().await;
    let marks = one.marks(article);
    let more = json!({ "itemRefs": [], "continuation": "abc" }).to_string();
    for list in [
        "[]",
        "<html>Log in</html>",
        "",
        "{}",
        "{\"itemRefs\":[{\"id\":",
        &more,
    ] {
        for which in 0..3 {
            {
                let mut state = reader.state();
                let state = &mut *state;
                let lists = [&mut state.newest, &mut state.starred, &mut state.unread];
                for (n, instead) in lists.into_iter().enumerate() {
                    *instead = (n == which).then(|| list.to_owned());
                }
            }
            let _ = one.try_sync().await;
            assert_eq!(one.marks(article), marks, "{list} {which}");
        }
    }
    {
        let mut state = reader.state();
        (state.newest, state.starred, state.unread) = (None, None, None);
        // All articles are gone, but the feeds are there.
        state.entries.clear();
    }
    let done = one.try_sync().await;
    assert!(matches!(done.ended, Err(SyncError::NotChosen)), "{done:?}");
    assert_eq!(one.marks(article), marks);
    assert_eq!(one.count("server_item WHERE gone_at IS NULL"), 1);
    assert!(
        reader.state().changes.iter().all(|(_, is_set, _)| *is_set),
        "{id}"
    );
}

/// The same feeds and IDs, but the marks of last week and no newer articles.
#[tokio::test]
async fn a_restored_server_takes_no_star() {
    let (reader, one) = both().await;
    let backup: Vec<_> = (0..4)
        .map(|n| reader.entry(A, &format!("old{n}")))
        .collect();
    let here: Vec<_> = (0..4)
        .map(|n| one.article(one.a, &format!("old{n}")))
        .collect();
    let backup = (reader.state().entries.clone(), backup);
    reader.entry(A, "new");
    let new = one.article(one.a, "new");
    one.sync().await;
    for article in here.iter().chain([&new]) {
        one.store().set_saved(*article, true).unwrap();
    }
    one.sync().await;
    one.sync().await;
    reader.changes();
    one.store().mark_read(here[0]).unwrap();
    {
        let mut state = reader.state();
        state.entries.clone_from(&backup.0);
        state.last_id = 4;
    }
    // The ID of the new one is given again.
    let again = reader.entry(A, "another");
    assert!(matches!(
        one.try_sync().await.ended,
        Err(SyncError::NotChosen)
    ));
    assert!(matches!(one.open(), Err(SyncError::NotChosen)));
    assert!(reader.changes().is_empty());
    for article in here.iter().chain([&new]) {
        assert!(one.marks(*article).1);
    }
    // The choice sends what is here.
    one.choose(FirstChoice::Both).await;
    one.sync().await;
    one.sync().await;
    assert!(backup.1.iter().all(|id| reader.marks(*id).1));
    assert_eq!(reader.marks(again), (false, false));
    assert!(reader.marks(backup.1[0]).0, "what waited");
    assert!(here.iter().all(|article| one.marks(*article).1));
}

#[tokio::test]
async fn nothing_was_restored_goes_on() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    one.sync().await;
    // The server cleaned up.
    reader.state().entries.remove(&id);
    let other = reader.entry(A, "two");
    let two = one.article(one.a, "two");
    reader.set(other, |entry| entry.is_saved = true);
    assert!(matches!(
        one.try_sync().await.ended,
        Err(SyncError::NotChosen)
    ));
    one.store().mark_read(two).unwrap();
    let session = one
        .app
        .connections
        .open_to_choose(&*one.app.secrets)
        .unwrap();
    session.trust().await.unwrap();
    for _ in 0..3 {
        one.sync().await;
    }
    // One that is gone there takes nothing away.
    assert_eq!(
        (one.marks(article), one.marks(two)),
        ((false, true), (true, true))
    );
    assert_eq!(reader.marks(other), (true, true));
    // It is no answer to a question that nobody asked.
    let again = session.trust().await;
    assert!(matches!(again, Err(SyncError::NotConnected)));
}

/// Old articles are cleaned up on every server, so what was seen long ago tells nothing.
#[tokio::test]
async fn only_what_was_seen_lately_tells_of_a_restored_server() {
    let (reader, one, id, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    one.sync().await;
    one.run("UPDATE server_item SET seen_at = '2020-01-01T00:00:00.000000000Z'");
    reader.state().entries.remove(&id);
    one.sync().await;
    one.sync().await;
    assert_eq!(one.marks(article), (false, true));
    assert_eq!(one.count("server_item WHERE gone_at IS NOT NULL"), 1);
}

#[tokio::test]
async fn a_slow_loss_of_stars_waits_too() {
    let (reader, one) = both().await;
    let names: Vec<_> = (0..30).map(|n| format!("n{n}")).collect();
    let there: Vec<_> = names.iter().map(|name| reader.entry(A, name)).collect();
    let here: Vec<_> = names.iter().map(|name| one.article(one.a, name)).collect();
    for id in &there {
        reader.set(*id, |entry| entry.is_saved = true);
    }
    one.sync().await;
    let saved = || here.iter().filter(|article| one.marks(**article).1).count();
    assert_eq!(saved(), 30);
    for (n, id) in there.iter().enumerate() {
        reader.set(*id, |entry| entry.is_saved = false);
        one.sync().await;
        assert_eq!(saved(), 30 - (n + 1).min(20));
    }
    let stars = one.stars();
    assert_eq!((stars.lost.len(), stars.going.len()), (20, 10));
    // One is saved there again, so it waits no longer.
    reader.set(there[29], |entry| entry.is_saved = true);
    one.sync().await;
    assert_eq!(one.stars().going.len(), 9);
    // A yes for some, and a no for the others, which are sent again.
    let going = one.stars().going;
    let answer = |stars: &[Uuid], is_yes| {
        let answered = one.store().answer_stars(one.connection(), stars, is_yes);
        answered.unwrap()
    };
    assert_eq!(answer(&going[..4], true), Some(4));
    assert_eq!(answer(&going[4..], false), Some(5));
    assert_eq!(answer(&going, true), Some(0));
    assert_eq!((saved(), one.stars().lost.len()), (6, 24));
    one.sync().await;
    one.sync().await;
    assert_eq!(there.iter().filter(|id| reader.marks(**id).1).count(), 6);
    assert_eq!(saved(), 6);
    // Not for another connection.
    let other = one.store().answer_stars(Uuid::now_v7(), &going, true);
    assert_eq!(other.unwrap(), None);
}

#[tokio::test]
async fn more_than_200_new_stars_wait() {
    let (reader, one) = both().await;
    let mut here = vec![];
    let mut items = vec![];
    for n in 0..205 {
        let id = reader.entry(A, &format!("n{n}"));
        reader.set(id, |entry| entry.is_saved = true);
        items.push(item(one.a, &format!("n{n}")));
    }
    for saved in one.store().save_items(items, None).unwrap() {
        if let feedstone_core::store::Saved::Created(id) = saved {
            here.push(id);
        }
    }
    one.sync().await;
    let saved = || here.iter().filter(|article| one.marks(**article).1).count();
    let coming = one.stars().coming;
    assert_eq!((saved(), coming.len()), (200, 5));
    let answer = |stars: &[Uuid], is_yes| {
        let answered = one.store().answer_stars(one.connection(), stars, is_yes);
        answered.unwrap()
    };
    assert_eq!(answer(&coming[..2], false), Some(2));
    assert_eq!(answer(&coming[2..], true), Some(3));
    one.sync().await;
    one.sync().await;
    assert_eq!((saved(), one.stars().coming.len()), (203, 0));
    // Those stay only there.
    assert_eq!(
        reader
            .state()
            .entries
            .values()
            .filter(|entry| entry.is_saved)
            .count(),
        205
    );
}

/// A server that says "read" for a list that was cut says nothing.
#[tokio::test]
async fn read_is_only_taken_from_a_whole_list() {
    let (reader, one, id, article) = with_one().await;
    reader.set(id, |entry| (entry.is_read, entry.is_saved) = (true, true));
    // One damaged ID.
    reader.state().unread = Some(json!({ "itemRefs": [{ "id": "<b>" }] }).to_string());
    one.sync().await;
    assert_eq!(one.marks(article), (false, true));
    assert_eq!(one.number("unread_was_whole"), 0);
    // What is read here is sent all the same.
    let other = reader.entry(A, "two");
    let two = one.article(one.a, "two");
    one.store().mark_read(two).unwrap();
    one.sync().await;
    assert_eq!(reader.marks(other), (true, false));
    reader.state().unread = None;
    one.sync().await;
    assert_eq!(
        (one.marks(article), one.number("unread_was_whole")),
        ((true, true), 1)
    );
}

#[tokio::test]
async fn bringing_both_together_sends_what_was_read_before() {
    let reader = Reader::new().await;
    for link in [A, B] {
        reader.state().feed(link);
    }
    let ids = ["one", "two"].map(|name| reader.entry(A, name));
    for (choice, expected) in [(FirstChoice::Take, false), (FirstChoice::Both, true)] {
        let one = Computer::new(&reader).await;
        let here = ["one", "two"].map(|name| one.article(one.a, name));
        one.store().mark_read(here[0]).unwrap();
        one.store().set_saved(here[1], true).unwrap();
        // Without a choice nothing is noted.
        assert_eq!(one.count("server_change"), 0);
        one.choose(choice).await;
        one.sync().await;
        one.sync().await;
        let there = ids.map(|id| reader.marks(id));
        assert_eq!(there, [(expected, false), (false, expected)]);
        assert_eq!(
            [one.marks(here[0]), one.marks(here[1])],
            [(true, false), (false, true)]
        );
        assert_eq!(one.count("server_change"), 0);
    }
}

/// Neither what the server says nor what the user does after disconnecting is noted.
#[tokio::test]
async fn disconnecting_during_a_sync_writes_nothing() {
    for path in [IDS, ITEMS, EDIT] {
        let (reader, one, id, article) = with_one().await;
        let other = reader.entry(A, "two");
        reader.set(other, |entry| entry.is_saved = true);
        let two = one.article(one.a, "two");
        reader.set(id, |entry| entry.is_saved = true);
        one.store().mark_read(article).unwrap();
        let connections = one.app.connections.clone();
        let before = Arc::new(Mutex::new(None));
        let (seen, sql) = (before.clone(), one.app.sql());
        reader.after(path, move || {
            connections.disconnect().unwrap();
            *seen.lock().unwrap() = Some(all(&sql));
        });
        let done = one.try_sync().await;
        assert!(
            matches!(done.ended, Err(SyncError::NotConnected)),
            "{path} {done:?}"
        );
        assert_eq!(
            Some(all(&one.app.sql())),
            before.lock().unwrap().take(),
            "{path}"
        );
        for table in ["server_item", "server_change", "server_star"] {
            assert_eq!(one.count(table), 0, "{path} {table}");
        }
        one.store().set_saved(two, true).unwrap();
        one.store().done_all(ListId::Feed(one.a), None).unwrap();
        assert_eq!(one.count("server_change"), 0);
    }
}

/// The same between any answer and its write: the store itself compares the connection.
#[tokio::test]
async fn nothing_is_written_for_another_connection() {
    let (_, one, _, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    let before = all(&one.app.sql());
    let (other, store) = (Uuid::now_v7(), one.store());
    let lists = feedstone_core::sync::protocol::Lists::default();
    let empty = feedstone_core::sync::protocol::Items {
        found: Default::default(),
        gone: vec![feedstone_core::sync::protocol::ItemId(1)],
    };
    assert!(store.begin_marks(other).unwrap().is_none());
    assert!(store.to_check(other).unwrap().is_none());
    assert!(store.is_as_known(other, &[], &empty).unwrap().is_none());
    assert!(store.items_of_changes(other).unwrap().is_none());
    assert!(
        store
            .items_to_ask(other, &lists, &HashSet::new())
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .take_items(other, &empty, &HashSet::new())
            .unwrap()
            .is_none()
    );
    assert!(store.note_marks_sent(other, &[]).unwrap().is_none());
    assert!(store.end_marks(other, &lists).unwrap().is_none());
    assert_eq!(all(&one.app.sql()), before);
}

/// The newest article of a feed whose address changed tells whether it is the same one.
#[tokio::test]
async fn a_renamed_feed_with_other_articles_is_another_feed() {
    for is_same in [true, false] {
        let (reader, one) = both().await;
        let id = reader.entry(A, "one");
        let article = one.article(one.a, "one");
        reader.entry(B, "newer");
        one.sync().await;
        let new = "https://a.example/new.xml";
        reader.state().feeds[0].url = new.into();
        if !is_same {
            // An ID of the same site and title that means something else now.
            reader.state().entries.remove(&id);
        }
        let other = reader.entry(new, "other");
        reader.set(other, |entry| entry.is_saved = true);
        let other = one.article(one.a, "other");
        one.sync().await;
        assert_eq!(one.marks(other), (false, is_same));
        let renamed = "server_feed WHERE renamed_from IS NOT NULL";
        assert_eq!(one.count(renamed), 0);
        one.sync().await;
        let gone = one.store().server_feeds().unwrap().unwrap().gone;
        assert_eq!(gone, if is_same { vec![] } else { vec![one.a] });
        assert_eq!(one.marks(article), (false, false));
    }
}

#[tokio::test]
async fn no_text_of_the_server_is_stored() {
    let (reader, one, _, _) = with_one().await;
    let hostile = reader.entry(A, "<script>SECRETTITLE</script>");
    reader.set(hostile, |entry| entry.is_saved = true);
    one.sync().await;
    let stored = format!("{:?}", all(&one.app.sql()));
    assert!(!stored.contains("SECRETTEXT") && !stored.contains("SECRETTITLE"));
    assert_eq!(one.number("stars_not_found"), 1);
}

#[tokio::test]
async fn no_request_removes_anything() {
    let (reader, one, _, article) = with_one().await;
    one.store().set_saved(article, true).unwrap();
    one.sync().await;
    one.store().remove_feed(one.a).unwrap();
    one.sync().await;
    one.store().set_saved(article, false).unwrap();
    one.sync().await;
    let paths: BTreeSet<_> = reader.state().paths.iter().cloned().collect();
    let known = [LOGIN, TOKEN, FEEDS, IDS, ITEMS, EDIT].map(String::from);
    assert_eq!(paths, known.into_iter().collect());
    let state = reader.state();
    assert_eq!((state.feeds.len(), state.entries.len()), (2, 1));
}

/// Without a server a click costs one look.
#[tokio::test]
async fn without_a_server_nothing_is_noted() {
    let app = App::new();
    let feed = follow(&app.store, A);
    let saved = app.store.save_items(vec![item(feed, "one")], None).unwrap();
    let feedstone_core::store::Saved::Created(article) = saved[0] else {
        panic!("new");
    };
    app.store.set_saved(article, true).unwrap();
    app.store.done_all(ListId::Feed(feed), None).unwrap();
    let count = "SELECT count(*) FROM server_change";
    let count: i64 = app.sql().query_row(count, [], |row| row.get(0)).unwrap();
    assert_eq!(count, 0);
    assert_eq!(app.store.server_stars().unwrap(), None);
}

/// What happened to one mark of one article since both sides last agreed.
#[derive(Clone, Default)]
struct Clicks {
    /// The last value that each of the two computers and the server gave it.
    last: [Option<bool>; 3],
}

const NAMES: [&str; 6] = [
    "only-a",
    "only-b",
    "alone",
    "story",
    "other-story",
    "splits",
];
/// From here on, both feeds have the article.
const STORIES: usize = 3;
const SPLITS: usize = 5;
/// Each question takes a connection of its own, and a computer has only some thousand free.
const SEEDS: RangeInclusive<u64> = 1..=8;

/// Random clicks on two computers and one server, syncs that end anywhere, answers that get lost, changes that the
/// server forgets, clicks during a sync, and stories that split and join. After each round all come to rest. Then a
/// mark is as somebody who touched it last left it, and one that nobody touched is as before.
#[tokio::test]
async fn whatever_happens_the_last_click_counts() {
    for seed in SEEDS {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % below
        };
        let (reader, one) = both().await;
        let two = Computer::chosen(&reader, FirstChoice::Both).await;
        let mut there: Vec<Vec<i64>> = vec![];
        for (n, name) in NAMES.iter().enumerate() {
            let feeds: &[&str] = match n {
                1 => &[B],
                n if n >= STORIES => &[A, B],
                _ => &[A],
            };
            there.push(feeds.iter().map(|feed| reader.entry(feed, name)).collect());
        }
        let mut computers = vec![];
        for computer in [one, two] {
            let mut ours: Vec<Vec<Uuid>> = vec![];
            for (n, name) in NAMES.iter().enumerate() {
                let feeds = match n {
                    1 => vec![computer.b],
                    n if n >= STORIES => vec![computer.a, computer.b],
                    _ => vec![computer.a],
                };
                ours.push(
                    feeds
                        .iter()
                        .map(|feed| computer.article(*feed, name))
                        .collect(),
                );
            }
            computer.sync().await;
            computers.push((Some(computer), ours));
        }
        // For each article here: whether the server and both computers have the marks.
        let mut before: Vec<(Vec<(bool, bool)>, Vec<Vec<(bool, bool)>>)> = vec![];
        let mut steps = vec![];
        for round in 0..3 {
            let clicks: Arc<Mutex<BTreeMap<(usize, bool), Clicks>>> = Arc::default();
            for _ in 0..random(14) {
                let (who, n) = (random(3), random(NAMES.len()));
                let what = random(6);
                steps.push((round, who, n, what));
                if who == 2 {
                    let ids = &there[n];
                    let id = ids[random(ids.len())];
                    let is_saved = what % 2 == 0;
                    let mut value = false;
                    reader.set(id, |entry| {
                        let mark = if is_saved {
                            &mut entry.is_saved
                        } else {
                            &mut entry.is_read
                        };
                        *mark = !*mark;
                        value = *mark;
                    });
                    clicks
                        .lock()
                        .unwrap()
                        .entry((n, is_saved))
                        .or_default()
                        .last[2] = Some(value);
                    continue;
                }
                let (computer, ours) = &mut computers[who];
                let one = computer.as_ref().unwrap();
                let article = ours[n][random(ours[n].len())];
                let (kind, clicks) = (random(5), clicks.clone());
                let store = one.app.store.clone();
                let sql = one.app.folder.join("test.db");
                let click = move || {
                    let marks = || marks_in(&rusqlite::Connection::open(&sql).unwrap(), article);
                    let was = marks();
                    match kind {
                        0 | 1 => store.set_saved(article, !was.1).unwrap(),
                        2 => store.mark_read(article).unwrap(),
                        3 => store.set_done(article, true).unwrap(),
                        _ => store.set_done(article, false).unwrap(),
                    }
                    let now = marks();
                    let mut clicks = clicks.lock().unwrap();
                    if was.0 != now.0 || kind == 2 {
                        clicks.entry((n, false)).or_default().last[who] = Some(now.0);
                    }
                    if was.1 != now.1 {
                        clicks.entry((n, true)).or_default().last[who] = Some(now.1);
                    }
                };
                match what {
                    0 | 1 => click(),
                    2 if n == SPLITS => {
                        let link = [
                            "https://news.example/elsewhere",
                            "https://news.example/splits",
                        ];
                        one.save(NewItem {
                            link: Some(url(link[random(2)])),
                            ..item(one.b, NAMES[SPLITS])
                        });
                    }
                    _ => {
                        match random(6) {
                            0 => reader.state().changing = Changing::LosesAnswer,
                            1 => reader.state().changing = Changing::Forgets,
                            2 => reader.state().ends_after = Some(random(12)),
                            3 | 4 => reader.after([FEEDS, IDS, ITEMS, EDIT][random(4)], click),
                            _ => {}
                        }
                        let _ = one.try_sync().await;
                        {
                            let mut state = reader.state();
                            (state.after, state.ends_after) = (None, None);
                            state.changing = Changing::Works;
                        }
                        if random(3) == 0 {
                            *computer = Some(computer.take().unwrap().restart());
                        }
                    }
                }
            }
            for _ in 0..3 {
                for (computer, _) in &computers {
                    let one = computer.as_ref().unwrap();
                    one.a_day_later();
                    one.sync().await;
                    one.run("DELETE FROM server_star");
                }
            }
            let told = format!("seed {seed}, round {round}, {steps:?}");
            let clicks = clicks.lock().unwrap().clone();
            let mut now = vec![];
            for (n, ids) in there.iter().enumerate() {
                let on_server: Vec<_> = ids.iter().map(|id| reader.marks(*id)).collect();
                let here = computers.iter().map(|(computer, ours)| {
                    let one = computer.as_ref().unwrap();
                    let marks = ours[n].iter().map(|id| marks_in(&one.app.sql(), *id));
                    marks.collect::<Vec<_>>()
                });
                now.push((on_server, here.collect::<Vec<_>>()));
            }
            for (n, (on_server, here)) in now.iter().enumerate() {
                for is_saved in [false, true] {
                    let told = format!("{} saved {is_saved}, {told}", NAMES[n]);
                    let mark = |marks: &(bool, bool)| if is_saved { marks.1 } else { marks.0 };
                    let there: Vec<_> = on_server.iter().map(mark).collect();
                    let clicks = clicks.get(&(n, is_saved));
                    if clicks.is_none() {
                        let was = before
                            .get(n)
                            .map(|(there, _)| there.iter().map(mark).collect());
                        assert_eq!(there, was.unwrap_or(vec![false; there.len()]), "{told}");
                    }
                    if n == SPLITS {
                        continue;
                    }
                    for (who, here) in here.iter().enumerate() {
                        let is_here = mark(&here[0]);
                        let is_done = !is_saved
                            && computers[who]
                                .0
                                .as_ref()
                                .unwrap()
                                .is_done(computers[who].1[n][0]);
                        let any = there.iter().any(|is_set| *is_set);
                        assert!(
                            is_here == any || (is_done && !any),
                            "{here:?} {there:?} {told}"
                        );
                    }
                    let last: Vec<_> = clicks.map_or(vec![], |clicks| {
                        let last = clicks.last.iter().enumerate();
                        last.filter_map(|(who, last)| Some((who, (*last)?)))
                            .collect()
                    });
                    match last[..] {
                        // On the server it is one article of the story.
                        [(who, value)] if n < STORIES || who < 2 => {
                            assert!(
                                there.iter().all(|is_set| *is_set == value),
                                "{there:?} {told}"
                            );
                        }
                        _ => {}
                    }
                }
            }
            for (computer, _) in &computers {
                let open = "server_change WHERE article_id NOT IN (
                    SELECT article_id FROM item WHERE item_key = 'splits')";
                assert_eq!(computer.as_ref().unwrap().count(open), 0, "{told}");
            }
            before = now;
        }
    }
}

/// A local "read" counts also when it is only done.
fn marks_in(sql: &rusqlite::Connection, article: Uuid) -> (bool, bool) {
    let marks = sql.query_row(
        "SELECT read_at IS NOT NULL OR done_at IS NOT NULL, saved_at IS NOT NULL
         FROM article JOIN item_state ON article_id = ifnull(lead_id, article.id)
         WHERE article.id = ?1 AND deleted_at IS NULL",
        [article.as_bytes()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    );
    marks.unwrap_or_default()
}

/// What waits for an article goes along when its feed becomes one with another.
#[tokio::test]
async fn a_change_moves_with_its_feed() {
    let (reader, one, id, article) = with_one().await;
    let old = follow(one.store(), "http://a.example/feed");
    let before = one.article(old, "one");
    // The server has only the other feed, but it had this one a moment ago.
    one.run("UPDATE server_feed SET state = 'gone' WHERE feed_id <> x'00' AND there_id IS NULL");
    one.store().set_saved(before, true).unwrap();
    let kept = one.store().settle_address(old, &url(A)).unwrap();
    assert_eq!(kept, one.a);
    for _ in 0..2 {
        one.sync().await;
    }
    assert_eq!(
        (reader.marks(id), one.marks(article)),
        ((false, true), (false, true))
    );
    assert_eq!(one.count("server_change"), 0);
}
