//! Queries for feeds, subscriptions and fetch state.

use std::fmt;
use std::sync::atomic::Ordering;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::{Id, Link, Store, StoreError, Time, collect_readable, not_found};

#[derive(Clone, PartialEq, Eq)]
pub struct Feed {
    pub id: Uuid,
    /// May hold a private token: never log it.
    pub url: Url,
    pub title: String,
}

impl fmt::Debug for Feed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Feed")
            .field("id", &self.id)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl Feed {
    fn from_row(row: &Row) -> rusqlite::Result<Feed> {
        Ok(Feed {
            id: row.get::<_, Id>("id")?.0,
            url: row.get::<_, Link>("url")?.0,
            title: row.get("title")?,
        })
    }
}

/// What is needed to fetch a feed politely.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchState {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// When to fetch again. `None` means as soon as possible.
    pub next_at: Option<Timestamp>,
    /// Failures since the last success.
    pub failures: u32,
    /// The site that the feed's link redirects to, when that is another one. Without the path,
    /// which may be private.
    pub moved_to: Option<Url>,
}

impl Store {
    /// Subscribes to a feed. One with the same address is kept, with the new title.
    pub fn add_feed(&self, url: &Url, title: &str) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let feed: Id = tx.query_row(
            "INSERT INTO feed (id, url, title) VALUES (?1, ?2, ?3)
             ON CONFLICT (url) DO UPDATE SET title = excluded.title
             RETURNING id",
            params![Id(Uuid::now_v7()), url.as_str(), title],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO subscription (id, feed_id, updated_at, device_id)
             VALUES (?1, ?2, ?3, (SELECT id FROM device))
             ON CONFLICT (feed_id) DO UPDATE SET
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL
             WHERE deleted_at IS NOT NULL",
            params![Id(Uuid::now_v7()), feed, Time(Timestamp::now())],
        )?;
        tx.commit()?;
        Ok(feed.0)
    }

    pub fn feed(&self, id: Uuid) -> Result<Option<Feed>, StoreError> {
        let conn = self.conn();
        let feed = conn.query_row(
            "SELECT id, url, title FROM feed WHERE id = ?1",
            [Id(id)],
            Feed::from_row,
        );
        Ok(feed.optional()?)
    }

    /// Every feed, in the order they were added.
    pub fn feeds(&self) -> Result<Vec<Feed>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare("SELECT id, url, title FROM feed ORDER BY id")?;
        let (feeds, skipped) = collect_readable(statement.query_map([], Feed::from_row)?)?;
        self.skipped_feeds.store(skipped, Ordering::Relaxed);
        Ok(feeds)
    }

    /// The feed's fetch state, which is the default until one is set.
    pub fn fetch_state(&self, feed: Uuid) -> Result<FetchState, StoreError> {
        fetch_state(&self.conn(), feed)
    }

    pub fn set_fetch_state(&self, feed: Uuid, s: &FetchState) -> Result<(), StoreError> {
        set_fetch_state(&self.conn(), feed, s)
    }

    /// Saves the state after a fetch that started from the state `started`. When another fetch
    /// changed it in the meantime, the items may be a mix of both answers, so the next fetch has to
    /// read everything: the ETag and the date are left out.
    pub(crate) fn finish_fetch(
        &self,
        feed: Uuid,
        started: &FetchState,
        mut s: FetchState,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if fetch_state(&tx, feed)? != *started {
            s.etag = None;
            s.last_modified = None;
        }
        set_fetch_state(&tx, feed, &s)?;
        tx.commit()?;
        Ok(())
    }
}

fn fetch_state(conn: &Connection, feed: Uuid) -> Result<FetchState, StoreError> {
    let state = conn.query_row(
        "SELECT etag, last_modified, next_at, coalesce(failures, 0), moved_to
         FROM feed LEFT JOIN fetch_state ON feed_id = id
         WHERE id = ?1",
        [Id(feed)],
        |row| {
            Ok(FetchState {
                etag: row.get(0)?,
                last_modified: row.get(1)?,
                next_at: row.get::<_, Option<Time>>(2)?.map(|time| time.0),
                failures: row.get(3)?,
                moved_to: row.get::<_, Option<Link>>(4)?.map(|link| link.0),
            })
        },
    );
    state.optional()?.ok_or(StoreError::NotFound)
}

fn set_fetch_state(conn: &Connection, feed: Uuid, s: &FetchState) -> Result<(), StoreError> {
    let saved = conn.execute(
        "INSERT OR REPLACE INTO fetch_state (
             feed_id, etag, last_modified, next_at, failures, moved_to
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            Id(feed),
            s.etag,
            s.last_modified,
            s.next_at.map(Time),
            s.failures,
            s.moved_to.as_ref().map(Url::as_str)
        ],
    );
    saved.map_err(not_found)?;
    Ok(())
}
