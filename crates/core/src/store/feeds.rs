//! Queries for feeds, subscriptions and fetch state.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, not_found};

/// What is needed to fetch a feed politely.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchState {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// When to fetch again. `None` means as soon as possible.
    pub next_at: Option<Timestamp>,
    /// Failures since the last success.
    pub failures: u32,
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

    /// The feed's fetch state, which is the default until one is set.
    pub fn fetch_state(&self, feed: Uuid) -> Result<FetchState, StoreError> {
        let conn = self.conn();
        let state = conn.query_row(
            "SELECT etag, last_modified, next_at, coalesce(failures, 0)
             FROM feed LEFT JOIN fetch_state ON feed_id = id
             WHERE id = ?1",
            [Id(feed)],
            |row| {
                Ok(FetchState {
                    etag: row.get(0)?,
                    last_modified: row.get(1)?,
                    next_at: row.get::<_, Option<Time>>(2)?.map(|time| time.0),
                    failures: row.get(3)?,
                })
            },
        );
        state.optional()?.ok_or(StoreError::NotFound)
    }

    pub fn set_fetch_state(&self, feed: Uuid, s: &FetchState) -> Result<(), StoreError> {
        let saved = self.conn().execute(
            "INSERT OR REPLACE INTO fetch_state (feed_id, etag, last_modified, next_at, failures)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                Id(feed),
                s.etag,
                s.last_modified,
                s.next_at.map(Time),
                s.failures
            ],
        );
        saved.map_err(not_found)?;
        Ok(())
    }
}
