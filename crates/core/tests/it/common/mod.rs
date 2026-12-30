//! What the tests of the store share.

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

use feedstone_core::ai::gate::Clock;
use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::catalogue::{CatalogueFeed, feeds};
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin, Sourced};
use feedstone_core::secrets::{InMemory, Secret, SecretError, SecretId, Secrets};
use feedstone_core::sources::Audio;
use feedstone_core::store::ai::{AiLimit, AiSession, JobKind, ModelChoice, Moment};
use feedstone_core::store::{
    Article, FeedError, FeedInfo, FeedTopic, FeedVersion, FetchState, NewItem, NewPage, Saved,
    Store, StoreError,
};
use rusqlite::Connection;
use rusqlite::types::Value;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{any, path};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

mod folder;
pub use folder::TestFolder;

pub const STORY: &str = "https://news.example/story";

/// Numbers that look random and are the same each time.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) % end
    }

    pub fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// A server that answers so to every request.
pub async fn serving(answer: impl Respond + 'static) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(answer).mount(&server).await;
    server
}

/// A store in its own folder, which is removed afterwards.
pub struct TestStore {
    pub store: Store,
    pub folder: TestFolder,
}

/// Changes about the AI as if the user agreed to them, whatever they saw.
pub trait Agreed {
    fn pick_ai(&self, job: JobKind, id: Uuid, model: &ModelChoice) -> Result<(), StoreError>;
    fn set_ai_automatic(&self, job: JobKind, automatic: bool) -> Result<(), StoreError>;
    fn set_ai_month_limit(&self, most: u64) -> Result<(), StoreError>;
    fn set_ai_token_limit(&self, id: Uuid, most: Option<u64>) -> Result<(), StoreError>;
}

impl Agreed for Store {
    fn pick_ai(&self, job: JobKind, id: Uuid, model: &ModelChoice) -> Result<(), StoreError> {
        let before = self.ai_choice(job)?;
        assert!(self.choose_ai(job, before.as_ref(), ai_session(self, id)?, model)?);
        Ok(())
    }

    fn set_ai_automatic(&self, job: JobKind, automatic: bool) -> Result<(), StoreError> {
        if !automatic {
            return self.stop_ai_automatic(job);
        }
        let choice = self.ai_choice(job)?.ok_or(StoreError::NotFound)?;
        let session = ai_session(self, choice.connection)?;
        assert!(self.start_ai_automatic(job, &choice, session)?);
        Ok(())
    }

    fn set_ai_month_limit(&self, most: u64) -> Result<(), StoreError> {
        assert!(self.set_ai_limit(AiLimit::Dollars(most), true)?);
        Ok(())
    }

    fn set_ai_token_limit(&self, id: Uuid, most: Option<u64>) -> Result<(), StoreError> {
        let connection = id;
        assert!(self.set_ai_limit(AiLimit::Tokens { connection, most }, true)?);
        Ok(())
    }
}

fn ai_session(store: &Store, id: Uuid) -> Result<AiSession, StoreError> {
    let all = store.ai_connections(Timestamp::now())?;
    let found = all.iter().find(|one| one.id == id);
    found.map(|one| one.session()).ok_or(StoreError::NotFound)
}

/// The file of a store that was just made. Each test starts with a copy, because Windows is slow at
/// what makes a database safe on the disk.
static EMPTY: LazyLock<Vec<u8>> = LazyLock::new(|| TestStore::with(None).file());

impl TestStore {
    pub fn new() -> Self {
        Self::with(Some(&EMPTY))
    }

    /// Another store with all that is in this one, for tests that try many things with one library.
    pub fn copy(&self) -> Self {
        Self::with(Some(&self.file()))
    }

    fn with(file: Option<&[u8]>) -> Self {
        let folder = TestFolder::new();
        let path = folder.join("test.db");
        if let Some(file) = file {
            fs::write(&path, file).unwrap();
        }
        let store = Store::open(&path).unwrap();
        TestStore { store, folder }
    }

    /// The whole database, also what is only in its journal yet.
    fn file(&self) -> Vec<u8> {
        let is_busy: bool = self
            .sql()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .unwrap();
        assert!(!is_busy);
        fs::read(self.folder.join("test.db")).unwrap()
    }

    /// Adds entries like the one of this article, `<name>-<first number>`, for the other numbers, each a
    /// minute newer. Gives the articles of all. The app would write each to the disk by itself, which
    /// takes long on Windows.
    pub fn repeat(&self, article: Uuid, name: &str, numbers: Range<usize>) -> Vec<Uuid> {
        let mut ids = vec![article];
        let sql = self.sql();
        let copy =
            "CREATE TEMP TABLE copy (id BLOB, first BLOB, old TEXT, name TEXT, minutes INTEGER);
            BEGIN;";
        sql.execute_batch(copy).unwrap();
        let old = format!("{name}-{}", numbers.start);
        for (minutes, n) in numbers.enumerate().skip(1) {
            let id = Uuid::now_v7();
            let copy = (
                id.as_bytes(),
                article.as_bytes(),
                &old,
                format!("{name}-{n}"),
                minutes as i64,
            );
            sql.execute("INSERT INTO copy VALUES (?1, ?2, ?3, ?4, ?5)", copy)
                .unwrap();
            ids.push(id);
        }
        sql.execute_batch(COPY).unwrap();
        ids
    }

    /// Opens the same file again, as after a restart.
    pub fn reopened(&self) -> Store {
        Store::open(&self.folder.join("test.db")).unwrap()
    }

    pub fn created(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) => id,
            other => panic!("expected a new article, got {other:?}"),
        }
    }

    pub fn save(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("one item is within the limits"),
        }
    }

    pub fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    pub fn text(&self, id: Uuid) -> String {
        plain_text(&self.article(id).blocks)
    }

    pub fn info(&self, feed: Uuid) -> FeedInfo {
        let infos = self.store.feed_infos().unwrap();
        infos.into_iter().find(|one| one.feed.id == feed).unwrap()
    }

    /// The database itself, to make what the app does not, such as damage.
    pub fn sql(&self) -> Connection {
        Connection::open(self.folder.join("test.db")).unwrap()
    }

    /// Changes the file from outside the app, as damage or another version of the app could.
    pub fn change(&self, sql: &str) {
        assert!(self.sql().execute(sql, []).unwrap() > 0, "{sql}");
    }

    pub fn stop(&self, feed: Uuid, at: Timestamp) {
        let state = FetchState {
            stopped_at: Some(at),
            ..FetchState::default()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    /// The address of the feed stopped answering, and the user adds it again.
    pub fn get_new_owner(&self, feed: Uuid) {
        self.stop(feed, Timestamp::now());
        let address = self.store.feed(feed).unwrap().unwrap().url;
        assert_eq!(self.store.add_feed(&address, "News", None).unwrap(), feed);
    }

    pub fn stop_with(&self, feed: Uuid, error: FeedError) {
        self.stop(feed, days_ago(1));
        let state = FetchState {
            last_error: Some(error),
            ..self.store.fetch_state(feed).unwrap()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    /// Since when the address may have another owner.
    pub fn owner(&self, feed: Uuid) -> Option<String> {
        let sql = "SELECT new_owner_at FROM feed WHERE id = ?1";
        let owner = self
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0));
        owner.unwrap()
    }

    /// The site as it is stored. `info` leaves out one that may hold a secret, and knows only followed feeds.
    pub fn site(&self, feed: Uuid) -> Option<String> {
        let sql = "SELECT site FROM feed WHERE id = ?1";
        let site = self
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0));
        site.unwrap()
    }

    /// A feed from before the app stored when each was added, so that none of its articles is old.
    pub fn feed(&self, name: &str) -> Uuid {
        let feed = self.new_feed(name);
        self.never_added(feed);
        feed
    }

    /// A feed that the user adds now.
    pub fn new_feed(&self, name: &str) -> Uuid {
        let link = url(&format!("https://{name}.example/feed"));
        self.store.add_feed(&link, name, None).unwrap()
    }

    pub fn never_added(&self, feed: Uuid) {
        let sql = "UPDATE subscription SET added_at = NULL WHERE feed_id = ?1";
        self.sql().execute(sql, [feed.as_bytes()]).unwrap();
    }
}

/// Makes the articles of `copy` from the first one, whose name they replace wherever it stands. The
/// index has not read them yet, and what tells whether the feed changed them is still that of the first.
const COPY: &str = "
    INSERT INTO article (id, first_seen, sort_date, title, site_name, page_key, pictures_of)
        SELECT copy.id, first_seen,
            strftime('%Y-%m-%dT%H:%M:%S.000000000Z', sort_date, minutes || ' minutes'),
            replace(title, old, name), site_name, replace(page_key, old, name), pictures_of
        FROM copy JOIN article ON article.id = first;
    INSERT INTO article_content (article_id, source, feed_version, metadata, block_format, blocks,
            text, is_excerpt, entry, lacks_pictures, origin)
        SELECT copy.id, source, feed_version, replace(metadata, old, name), block_format,
            replace(blocks, old, name), replace(text, old, name), is_excerpt, replace(entry, old, name),
            lacks_pictures, origin
        FROM copy JOIN article_content ON article_id = first;
    INSERT INTO item (feed_id, item_key, article_id, link, normalized_link, title_key, published,
            fingerprint)
        SELECT feed_id, name, copy.id, replace(link, old, name), replace(normalized_link, old, name),
            replace(title_key, old, name), published, fingerprint
        FROM copy JOIN item ON article_id = first;
    INSERT INTO search_row (article_id, outdated) SELECT id, 1 FROM copy;
    COMMIT;";

/// The page of an article without anything in it.
/// With as many words as a usual page: with hardly any, it would not be shown for a feed of another site.
pub fn page(loaded_for: FeedVersion) -> NewPage {
    NewPage {
        loaded_for,
        final_url: url("https://page.example/"),
        metadata: Metadata {
            word_count: 500,
            ..Metadata::default()
        },
        tags: vec![],
        blocks: vec![],
        text: String::new(),
    }
}

pub fn days_ago(days: i64) -> Timestamp {
    Timestamp::now() - SignedDuration::from_hours(24 * days)
}

/// The migration of the AI, whatever its number.
macro_rules! take_back_ai {
    () => {
        "
    DROP TABLE ai_day;
    DROP TABLE ai_usage;
    DROP TABLE ai_choice;
    DROP TABLE ai_model;
    DROP TABLE ai_connection;
    DROP TABLE ai_budget;
    ALTER TABLE subscription DROP COLUMN ai_allowed;"
    };
}

/// Takes back migrations 16 and 17: their tables, and the new columns of tables that existed before.
macro_rules! take_back_16 {
    () => {
        "
    DROP TABLE server;
    DROP TABLE server_feed;
    DROP TABLE server_password;
    DROP TABLE interest;
    DROP INDEX daily_pick_by_feed;
    ALTER TABLE subscription DROP COLUMN topic;
    ALTER TABLE subscription DROP COLUMN topic_at;
    ALTER TABLE daily_pick DROP COLUMN reason;
    ALTER TABLE daily_pick DROP COLUMN feed_id;
    ALTER TABLE closed_day DROP COLUMN is_full;"
    };
}

/// Takes back migrations 15 to 17, and that of the AI.
macro_rules! take_back_15 {
    () => {
        concat!(take_back_ai!(), take_back_16!(), "DROP TABLE feed_owner;")
    };
}

pub const BACK_TO_VERSION_14: &str = concat!(take_back_15!(), "PRAGMA user_version = 14;");

/// Takes back migrations 14 and later. The view is only there to be dropped again.
macro_rules! take_back_14_and_later {
    () => {
        concat!(
            take_back_15!(),
            "
    DROP VIEW article_card;
    DROP VIEW entry_icon;
    DROP TRIGGER icon_of_another_site;
    DROP TABLE feed_icon;
    DROP TABLE thumbnail;
    DROP TABLE picture_request;
    DROP INDEX article_without_pictures_of;
    ALTER TABLE article DROP COLUMN pictures_of;
    ALTER TABLE fetch_state DROP COLUMN no_page_pictures_until;
    CREATE VIEW article_card AS SELECT id FROM article;"
        )
    };
}

pub const BACK_TO_VERSION_13: &str =
    concat!(take_back_14_and_later!(), "PRAGMA user_version = 13;");

/// Takes back migrations 13 and later.
macro_rules! take_back_13_and_later {
    () => {
        concat!(
            take_back_14_and_later!(),
            "
    DROP TABLE article_content_state;
    DROP TABLE article_version_state;
    DROP TABLE article_version;
    DROP INDEX recent_content_by_time;
    CREATE INDEX recent_content_by_time ON recent_content (feed_id, saved_at, bytes);
    ALTER TABLE recent_content DROP COLUMN kept_bytes;
    ALTER TABLE recent_content DROP COLUMN loose_bytes;
    ALTER TABLE article_content DROP COLUMN seen_at;
    ALTER TABLE article_content DROP COLUMN is_covered;
    ALTER TABLE feed DROP COLUMN new_owner_at;
    ALTER TABLE article_content DROP COLUMN text_of;"
        )
    };
}

pub const BACK_TO_VERSION_12: &str =
    concat!(take_back_13_and_later!(), "PRAGMA user_version = 12;");

/// Takes back migrations 12 and later.
macro_rules! take_back_12_and_later {
    () => {
        concat!(
            take_back_13_and_later!(),
            "
    ALTER TABLE fetch_state DROP COLUMN failing_since;
    ALTER TABLE fetch_state DROP COLUMN failing_days;
    ALTER TABLE fetch_state DROP COLUMN gone_days;
    ALTER TABLE fetch_state DROP COLUMN counted_at;
    ALTER TABLE fetch_state DROP COLUMN stopped_at;"
        )
    };
}

pub const BACK_TO_VERSION_11: &str =
    concat!(take_back_12_and_later!(), "PRAGMA user_version = 11;");

/// Takes back migrations 11 and later. The view reads `item`, but none of its new columns.
macro_rules! take_back_11_and_later {
    () => {
        concat!(
            take_back_12_and_later!(),
            "
    DROP TABLE listening;
    ALTER TABLE item DROP COLUMN audio;
    ALTER TABLE item DROP COLUMN audio_seconds;
    ALTER TABLE article DROP COLUMN shows_sound;"
        )
    };
}

pub const BACK_TO_VERSION_10: &str =
    concat!(take_back_11_and_later!(), "PRAGMA user_version = 10;");

/// Takes back migrations 9 and later. The view is only there to be dropped again.
macro_rules! take_back_9_and_later {
    () => {
        concat!(
            take_back_11_and_later!(),
            "
    DROP TABLE search_index;
    DROP TABLE search_row;
    DROP VIEW article_card;
    DROP INDEX article_by_page;
    DROP INDEX article_by_lead;
    DROP INDEX lead_by_date;
    ALTER TABLE article DROP COLUMN page_key;
    ALTER TABLE article DROP COLUMN lead_id;
    ALTER TABLE article DROP COLUMN shown_id;
    ALTER TABLE article_content DROP COLUMN origin;
    CREATE VIEW article_card AS SELECT id FROM article;"
        )
    };
}

pub const BACK_TO_VERSION_8: &str = concat!(take_back_9_and_later!(), "PRAGMA user_version = 8;");

/// Takes back migrations 5 and later, as a database of version 4 had none of them.
pub const BACK_TO_VERSION_4: &str = concat!(
    take_back_9_and_later!(),
    "
    DROP TABLE allowed_host;
    DROP TABLE folder_feed;
    DROP TABLE folder;
    ALTER TABLE feed DROP COLUMN no_pages;
    ALTER TABLE item DROP COLUMN discussion;
    ALTER TABLE item DROP COLUMN points;
    ALTER TABLE subscription DROP COLUMN added_at;
    ALTER TABLE subscription DROP COLUMN private;
    ALTER TABLE subscription DROP COLUMN full_page;
    ALTER TABLE subscription DROP COLUMN name;
    ALTER TABLE subscription DROP COLUMN check_interval;
    ALTER TABLE item_state DROP COLUMN is_old;
    ALTER TABLE fetch_state DROP COLUMN interval_s;
    ALTER TABLE article_content DROP COLUMN entry;
    ALTER TABLE fetch_state DROP COLUMN paused_until;
    ALTER TABLE article_content DROP COLUMN lacks_pictures;
    PRAGMA user_version = 4;"
);

pub fn is_not_found<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
}

pub fn is_not_allowed<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::NotAllowed)), "{result:?}");
}

pub fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

pub fn sourced<T>(value: T, origin: Origin) -> Option<Sourced<T>> {
    Some(Sourced { value, origin })
}

pub fn paragraph(text: String) -> Vec<Block> {
    let text = vec![Inline::Text(text)];
    let kind = BlockKind::Paragraph { text };
    vec![Block { id: 0, kind }]
}

/// An item with a title and a paragraph, whose link is made from its key.
pub fn item(feed_id: Uuid, key: &str) -> NewItem {
    let blocks = paragraph(format!("Text of {key}"));
    NewItem {
        feed_id,
        item_key: key.into(),
        link: Some(url(&format!("https://news.example/{key}"))),
        metadata: Metadata {
            title: sourced(key.into(), Origin::Feed),
            ..Metadata::default()
        },
        tags: vec![],
        text: plain_text(&blocks),
        blocks,
        is_excerpt: false,
        lacks_pictures: false,
        discussion: None,
        points: None,
        audio: None,
        origin: None,
    }
}

pub fn episode(link: &str, seconds: u32) -> Option<Audio> {
    Some(Audio {
        url: url(link),
        seconds: Some(seconds),
    })
}

impl TestStore {
    pub fn choose_topic(&self, feed: Uuid, topic: &'static str) {
        let topic = FeedTopic::Chosen(topic);
        self.store.set_feed_topic(feed, topic).unwrap();
    }

    /// Follows a feed of the catalogue, by its ID there. None of its articles is old.
    pub fn follow_known(&self, id: &str) -> Uuid {
        let known = catalogue_feed(id);
        let feed = self.store.add_feed(&known.url, &known.title, None).unwrap();
        self.never_added(feed);
        feed
    }

    /// A new article, published so many hours ago.
    pub fn post(&self, feed: Uuid, key: &str, hours: i64) -> Uuid {
        self.created(published_ago(item(feed, key), hours))
    }

    /// So many new articles of a feed, named after it, all from the same hour.
    pub fn posts(&self, feed: Uuid, hours: i64, numbers: Range<usize>) -> Vec<Uuid> {
        let posts = numbers.map(|n| self.post(feed, &format!("{feed}-{n}"), hours));
        posts.collect()
    }

    /// Has the story with an entry of this feed, which came from this site.
    pub fn tells(&self, feed: Uuid, site: &str) -> Uuid {
        self.created(NewItem {
            link: Some(url(STORY)),
            origin: Some(url(&format!("https://{site}/"))),
            ..published_ago(item(feed, &format!("{site}-story")), 1)
        })
    }

    pub fn open_home(&self, day: Date) {
        self.store.home(Timestamp::now(), day, None).unwrap();
    }

    /// Picks an article of this feed on this day, which is done afterwards.
    pub fn pick_once(&self, feed: Uuid, day: Date) {
        let id = self.post(feed, &format!("{feed}-once"), 1);
        self.open_home(day);
        assert!(self.picks_of(day).contains_key(&id));
        self.store.set_done(id, true).unwrap();
    }

    /// Which of two feeds with the same topic gets the only free place of a day. As far as their turns are equal
    /// it is the second one, because its article is newer.
    pub fn last_place(&self, day: Date, feeds: [Uuid; 2]) -> Uuid {
        self.posts(self.follow_known("universe_today"), 1, 0..10);
        self.open_home(day);
        // One that is already full makes room by hand.
        let one = "UPDATE daily_pick SET deleted_at = updated_at WHERE id = (
            SELECT id FROM daily_pick WHERE day = ?1 AND deleted_at IS NULL LIMIT 1)";
        assert_eq!(self.sql().execute(one, [day.to_string()]).unwrap(), 1);
        let both = feeds.map(|feed| self.post(feed, &format!("{feed}-last"), 1));
        self.open_home(day);
        let picks = self.picks_of(day);
        let place = both.iter().position(|id| picks.contains_key(id));
        assert_eq!(picks.len(), 10);
        feeds[place.unwrap()]
    }

    /// Damages the ID of one pick.
    pub fn damage_a_pick(&self) {
        self.change("UPDATE daily_pick SET id = x'02' WHERE id = (SELECT min(id) FROM daily_pick)");
    }

    /// The live picks of a day: the article, the feed whose turn it was, and the reason, as they are stored.
    pub fn picks_of(&self, day: Date) -> HashMap<Uuid, (Option<Uuid>, Option<String>)> {
        let sql = self.sql();
        let picks = "SELECT article_id, feed_id, reason FROM daily_pick
            WHERE day = ?1 AND deleted_at IS NULL";
        let mut picks = sql.prepare(picks).unwrap();
        let picks = picks.query_map([day.to_string()], |row| {
            let feed: Option<[u8; 16]> = row.get(1)?;
            let turn = (feed.map(Uuid::from_bytes), row.get(2)?);
            Ok((Uuid::from_bytes(row.get(0)?), turn))
        });
        picks.unwrap().map(Result::unwrap).collect()
    }
}

pub fn published_ago(mut item: NewItem, hours: i64) -> NewItem {
    let at = Timestamp::now() - SignedDuration::from_hours(hours);
    item.metadata.published = sourced(ArticleDate { at, exact: true }, Origin::Feed);
    item
}

pub fn catalogue_feed(id: &str) -> &'static CatalogueFeed {
    feeds().iter().find(|feed| feed.id == id).unwrap()
}

/// Every row of every table.
pub fn all(sql: &Connection) -> Vec<(String, Vec<Vec<Value>>)> {
    let names = "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name";
    let mut names = sql.prepare(names).unwrap();
    let names = names.query_map([], |row| row.get(0)).unwrap();
    let names: Vec<String> = names.map(Result::unwrap).collect();
    let rows = |name: &String| {
        let mut all = sql.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let count = all.column_count();
        let rows = all.query_map([], |row| (0..count).map(|n| row.get(n)).collect());
        rows.unwrap().map(Result::unwrap).collect()
    };
    names
        .iter()
        .map(|name| (name.clone(), rows(name)))
        .collect()
}

/// A clock in UTC that a test can change.
#[derive(Clone)]
pub struct Hand(Arc<Mutex<Timestamp>>);

impl Hand {
    pub fn at(now: &str) -> Hand {
        Hand(Arc::new(Mutex::new(now.parse().unwrap())))
    }

    pub fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }

    pub fn set(&self, now: Timestamp) {
        *self.0.lock().unwrap() = now;
    }

    pub fn pass(&self, time: SignedDuration) {
        self.set(self.now() + time);
    }
}

impl Clock for Hand {
    fn moment(&self) -> Moment {
        let now = self.now();
        Moment {
            now,
            today: now.to_string()[..10].parse().unwrap(),
        }
    }

    fn start_of(&self, day: Date) -> Timestamp {
        format!("{day}T00:00:00Z").parse().unwrap()
    }
}

/// What is mounted later wins.
pub async fn answer(server: &MockServer, at: &str, answer: ResponseTemplate) {
    let count = server.received_requests().await.unwrap().len();
    let priority = u8::try_from(200 - count).unwrap();
    let mock = Mock::given(path(at)).respond_with(answer);
    mock.with_priority(priority).mount(server).await;
}

/// Something that happens while the system asks the user about a secret.
pub struct Asking<'a> {
    secrets: &'a InMemory,
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send + 'a>>>,
}

impl<'a> Asking<'a> {
    pub fn new(secrets: &'a InMemory, meanwhile: impl FnOnce() + Send + 'a) -> Asking<'a> {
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
