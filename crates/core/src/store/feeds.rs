//! Queries for feeds, subscriptions and fetch state.

use std::fmt;
use std::sync::atomic::Ordering;

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Params, Row, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::{Id, Link, Store, StoreError, Time, collect_readable, not_found, readable};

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

/// A feed as shown in the list of feeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedInfo {
    pub feed: Feed,
    /// The site the feed belongs to, as the feed says.
    pub site: Option<Url>,
    pub important: bool,
    /// Articles that are neither read nor done.
    pub unread: u32,
    /// Why the last refresh failed. `None` when it worked.
    pub last_error: Option<FeedError>,
}

/// Why a feed could not be refreshed. The UI has a text for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedError {
    NotAFeed,
    InvalidLink,
    BlockedAddress,
    NotFound,
    Network,
    Timeout,
    TooLarge,
    /// The site does not let us read the feed.
    Refused,
    /// The site itself has a problem.
    Server,
    /// The database failed, not the feed.
    Storage,
    Unknown,
}

/// What is needed to fetch a feed politely.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchState {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// When to fetch again. `None` means as soon as possible.
    pub next_at: Option<Timestamp>,
    /// Until when the server asked for a pause, which holds even when the user asks to refresh.
    pub paused_until: Option<Timestamp>,
    /// Failures since the last success.
    pub failures: u32,
    /// The site that the feed's link redirects to, when that is another one. Without the path,
    /// which may be private.
    pub moved_to: Option<Url>,
    /// Why the last fetch failed. `None` after a success.
    pub last_error: Option<FeedError>,
}

impl Store {
    /// Subscribes to a feed. One with the same address is kept, with the new title and site. One
    /// that was removed comes back without its importance: only `restore_feed` keeps that.
    pub fn add_feed(&self, url: &Url, title: &str, site: Option<&Url>) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let feed: Id = tx.query_row(
            "INSERT INTO feed (id, url, title, site) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (url) DO UPDATE SET title = excluded.title, site = excluded.site
             RETURNING id",
            params![
                Id(Uuid::now_v7()),
                url.as_str(),
                title,
                site.map(Url::as_str)
            ],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO subscription (id, feed_id, updated_at, device_id)
             VALUES (?1, ?2, ?3, (SELECT id FROM device))
             ON CONFLICT (feed_id) DO UPDATE SET
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL,
                 important = 0
             WHERE deleted_at IS NOT NULL",
            params![Id(Uuid::now_v7()), feed, Time(Timestamp::now())],
        )?;
        tx.commit()?;
        Ok(feed.0)
    }

    /// Unsubscribes from a feed. Its articles leave Home, and the saved ones stay in the saved
    /// list. Everything is kept for `restore_feed`.
    pub fn remove_feed(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now())],
        )
    }

    /// Undoes `remove_feed`. The feed has its importance again. One that is not removed stays as it
    /// is.
    pub fn restore_feed(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 updated_at = iif(deleted_at IS NULL, updated_at, ?2),
                 device_id = iif(deleted_at IS NULL, device_id, (SELECT id FROM device)),
                 deleted_at = NULL
             WHERE feed_id = ?1",
            params![Id(id), Time(Timestamp::now())],
        )
    }

    /// The daily set is picked from important feeds. Picks made before stay.
    pub fn set_feed_important(&self, id: Uuid, important: bool) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 important = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), important],
        )
    }

    /// Runs an update of one subscription, which must exist.
    fn change_subscription(&self, sql: &str, params: impl Params) -> Result<(), StoreError> {
        match self.conn().execute(sql, params)? {
            0 => Err(StoreError::NotFound),
            _ => Ok(()),
        }
    }

    /// The feeds the user is subscribed to, in the order they were added. Damaged ones are left
    /// out: see `skipped`.
    pub fn feed_infos(&self) -> Result<Vec<FeedInfo>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, title, site, important, last_error, (
                 SELECT count(DISTINCT item.article_id)
                 FROM item
                 LEFT JOIN item_state ON item_state.article_id = item.article_id
                     AND item_state.deleted_at IS NULL
                 WHERE item.feed_id = feed.id AND read_at IS NULL AND done_at IS NULL
             ) AS unread
             FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id
             WHERE deleted_at IS NULL
             ORDER BY feed.id",
        )?;
        let infos = statement.query_map([], |row| {
            Ok(FeedInfo {
                feed: Feed::from_row(row)?,
                // Not needed to show the feed, so a damaged one counts as none.
                site: readable(row.get::<_, Option<Link>>("site"))?
                    .flatten()
                    .map(|link| link.0),
                important: row.get("important")?,
                unread: row.get("unread")?,
                last_error: row.get("last_error")?,
            })
        })?;
        let (infos, skipped) = collect_readable(infos)?;
        self.skipped_feeds.store(skipped, Ordering::Relaxed);
        Ok(infos)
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

    /// The feeds to refresh: those the user is subscribed to, in the order they were added.
    pub fn feeds(&self) -> Result<Vec<Feed>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT feed.id, url, title FROM feed JOIN subscription ON feed_id = feed.id
             WHERE deleted_at IS NULL
             ORDER BY feed.id",
        )?;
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
        "SELECT etag, last_modified, next_at, coalesce(failures, 0), moved_to, last_error,
             paused_until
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
                last_error: row.get(5)?,
                paused_until: row.get::<_, Option<Time>>(6)?.map(|time| time.0),
            })
        },
    );
    state.optional()?.ok_or(StoreError::NotFound)
}

fn set_fetch_state(conn: &Connection, feed: Uuid, s: &FetchState) -> Result<(), StoreError> {
    let saved = conn.execute(
        "INSERT OR REPLACE INTO fetch_state (
             feed_id, etag, last_modified, next_at, failures, moved_to, last_error,
             paused_until
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            Id(feed),
            s.etag,
            s.last_modified,
            s.next_at.map(Time),
            s.failures,
            s.moved_to.as_ref().map(Url::as_str),
            s.last_error,
            s.paused_until.map(Time)
        ],
    );
    saved.map_err(not_found)?;
    Ok(())
}

impl ToSql for FeedError {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            FeedError::NotAFeed => "not_a_feed",
            FeedError::InvalidLink => "invalid_link",
            FeedError::BlockedAddress => "blocked_address",
            FeedError::NotFound => "not_found",
            FeedError::Network => "network",
            FeedError::Timeout => "timeout",
            FeedError::TooLarge => "too_large",
            FeedError::Refused => "refused",
            FeedError::Server => "server",
            FeedError::Storage => "storage",
            FeedError::Unknown => "unknown",
        };
        name.to_sql(to)
    }
}

impl FromSql for FeedError {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "not_a_feed" => FeedError::NotAFeed,
            "invalid_link" => FeedError::InvalidLink,
            "blocked_address" => FeedError::BlockedAddress,
            "not_found" => FeedError::NotFound,
            "network" => FeedError::Network,
            "timeout" => FeedError::Timeout,
            "too_large" => FeedError::TooLarge,
            "refused" => FeedError::Refused,
            "server" => FeedError::Server,
            "storage" => FeedError::Storage,
            // Also a name from a newer version of the app.
            _ => FeedError::Unknown,
        })
    }
}
