//! What the tests of the store share.

use std::fs;
use std::path::PathBuf;

use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::metadata::{Metadata, Origin, Sourced};
use feedstone_core::store::{FeedInfo, FeedVersion, NewItem, NewPage, Saved, Store, StoreError};
use rusqlite::Connection;
use url::Url;
use uuid::Uuid;

/// A store in its own folder, which is removed afterwards.
pub struct TestStore {
    pub folder: PathBuf,
    pub store: Store,
}

impl TestStore {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        fs::create_dir(&folder).unwrap();
        let store = Store::open(&folder.join("test.db")).unwrap();
        TestStore { folder, store }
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

/// The page of an article without anything in it.
#[allow(dead_code, reason = "not every test uses it")]
pub fn page(loaded_for: FeedVersion) -> NewPage {
    NewPage {
        loaded_for,
        final_url: url("https://page.example/"),
        metadata: Metadata::default(),
        tags: vec![],
        blocks: vec![],
        text: String::new(),
    }
}

/// Takes back migrations 9 and later. The view is only there to be dropped again.
macro_rules! take_back_9_and_later {
    () => {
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
        origin: None,
    }
}
