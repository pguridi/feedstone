//! What the tests of the store share.

use jiff::{SignedDuration, Timestamp};
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::LazyLock;

use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::catalogue::{CatalogueFeed, feeds};
use feedstone_core::extract::metadata::{Metadata, Origin, Sourced};
use feedstone_core::sources::Audio;
use feedstone_core::store::{
    FeedError, FeedInfo, FeedVersion, FetchState, NewItem, NewPage, Saved, Store, StoreError,
};
use rusqlite::Connection;
use url::Url;
use uuid::Uuid;

/// A store in its own folder, which is removed afterwards.
pub struct TestStore {
    pub folder: PathBuf,
    pub store: Store,
}

/// The file of a store that was just made. Each test starts with a copy, because Windows is slow at
/// what makes a database safe on the disk.
static EMPTY: LazyLock<Vec<u8>> = LazyLock::new(|| TestStore::with(None).file());

impl TestStore {
    pub fn new() -> Self {
        Self::with(Some(&EMPTY))
    }

    /// Another store with all that is in this one, for tests that try many things with one library.
    #[allow(dead_code, reason = "not every test uses it")]
    pub fn copy(&self) -> Self {
        Self::with(Some(&self.file()))
    }

    fn with(file: Option<&[u8]>) -> Self {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("test.db");
        if let Some(file) = file {
            fs::write(&path, file).unwrap();
        }
        let store = Store::open(&path).unwrap();
        TestStore { folder, store }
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
    #[allow(dead_code, reason = "not every test uses it")]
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
    #[allow(dead_code, reason = "not every test uses it")]
    pub fn reopened(&self) -> Store {
        Store::open(&self.folder.join("test.db")).unwrap()
    }

    #[allow(dead_code, reason = "not every test uses it")]
    pub fn created(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) => id,
            other => panic!("expected a new article, got {other:?}"),
        }
    }

    #[allow(dead_code, reason = "not every test uses it")]
    pub fn info(&self, feed: Uuid) -> FeedInfo {
        let infos = self.store.feed_infos().unwrap();
        infos.into_iter().find(|one| one.feed.id == feed).unwrap()
    }

    /// The database itself, to make what the app does not, such as damage.
    pub fn sql(&self) -> Connection {
        Connection::open(self.folder.join("test.db")).unwrap()
    }

    /// Changes the file from outside the app, as damage or another version of the app could.
    #[allow(dead_code, reason = "not every test uses it")]
    pub fn change(&self, sql: &str) {
        assert!(self.sql().execute(sql, []).unwrap() > 0, "{sql}");
    }

    #[allow(dead_code, reason = "not every test uses it")]
    pub fn stop(&self, feed: Uuid, at: Timestamp) {
        let state = FetchState {
            stopped_at: Some(at),
            ..FetchState::default()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    #[allow(dead_code, reason = "not every test uses it")]
    pub fn stop_with(&self, feed: Uuid, error: FeedError) {
        self.stop(feed, days_ago(1));
        let state = FetchState {
            last_error: Some(error),
            ..self.store.fetch_state(feed).unwrap()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    /// Since when the address may have another owner.
    #[allow(dead_code, reason = "not every test uses it")]
    pub fn owner(&self, feed: Uuid) -> Option<String> {
        let sql = "SELECT new_owner_at FROM feed WHERE id = ?1";
        let owner = self
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0));
        owner.unwrap()
    }

    /// The site as it is stored. `info` leaves out one that may hold a secret, and knows only followed feeds.
    #[allow(dead_code, reason = "not every test uses it")]
    pub fn site(&self, feed: Uuid) -> Option<String> {
        let sql = "SELECT site FROM feed WHERE id = ?1";
        let site = self
            .sql()
            .query_row(sql, [feed.as_bytes()], |row| row.get(0));
        site.unwrap()
    }

    /// A feed from before the app stored when each was added, so that none of its articles is old.
    #[allow(dead_code, reason = "not every test uses it")]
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

    #[allow(dead_code, reason = "not every test uses it")]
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
#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
pub fn days_ago(days: i64) -> Timestamp {
    Timestamp::now() - SignedDuration::from_hours(24 * days)
}

macro_rules! take_back_15 {
    () => {
        "DROP TABLE feed_owner;"
    };
}

#[allow(dead_code, reason = "not every test uses it")]
pub const BACK_TO_VERSION_14: &str = concat!(take_back_15!(), "PRAGMA user_version = 14;");

/// Takes back migrations 14 and 15. The view is only there to be dropped again.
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

#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
pub const BACK_TO_VERSION_8: &str = concat!(take_back_9_and_later!(), "PRAGMA user_version = 8;");

/// Takes back migrations 5 and later, as a database of version 4 had none of them.
#[allow(dead_code, reason = "not every test uses it")]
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

impl Drop for TestStore {
    fn drop(&mut self) {
        // Windows refuses while the database is open; the system cleans up its temporary folder.
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[allow(dead_code, reason = "not every test uses it")]
pub fn is_not_found<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
}

pub fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

#[allow(dead_code, reason = "not every test uses it")]
pub fn sourced<T>(value: T, origin: Origin) -> Option<Sourced<T>> {
    Some(Sourced { value, origin })
}

#[allow(dead_code, reason = "not every test uses it")]
pub fn paragraph(text: String) -> Vec<Block> {
    let text = vec![Inline::Text(text)];
    let kind = BlockKind::Paragraph { text };
    vec![Block { id: 0, kind }]
}

#[allow(dead_code, reason = "not every test uses it")]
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

#[allow(dead_code, reason = "not every test uses it")]
pub fn episode(link: &str, seconds: u32) -> Option<Audio> {
    Some(Audio {
        url: url(link),
        seconds: Some(seconds),
    })
}

#[allow(dead_code, reason = "not every test uses it")]
pub fn catalogue_feed(id: &str) -> &'static CatalogueFeed {
    feeds().iter().find(|feed| feed.id == id).unwrap()
}
