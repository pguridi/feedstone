//! What the user did with each article.

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, merge, or_missing, readable};
use crate::extract::metadata::Metadata;

/// What was published longer than this before its feed was added is no news.
const NEWS: SignedDuration = SignedDuration::from_hours(7 * 24);

/// When the user did each thing with an article. `None` when they did not, or undid it.
#[derive(Clone, Copy, Default, PartialEq)]
struct State {
    read_at: Option<Timestamp>,
    done_at: Option<Timestamp>,
    saved_at: Option<Timestamp>,
}

impl Store {
    pub fn mark_read(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_state(id, |state, now| state.read_at = Some(now))
    }

    /// Done articles leave Home but stay stored.
    pub fn set_done(&self, id: Uuid, done: bool) -> Result<(), StoreError> {
        self.change_state(id, |state, now| {
            state.done_at = done.then(|| state.done_at.unwrap_or(now));
        })
    }

    pub fn set_saved(&self, id: Uuid, saved: bool) -> Result<(), StoreError> {
        self.change_state(id, |state, now| {
            state.saved_at = saved.then(|| state.saved_at.unwrap_or(now));
        })
    }

    /// Changes one state and keeps the others. A state that was deleted starts empty.
    fn change_state(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut State, Timestamp),
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Those of a story belong to the article that stands for it.
        let id = merge::lead(&tx, id)?;
        let now = Timestamp::now();
        let mut is_damaged = false;
        let before = tx
            .prepare_cached(
                "SELECT read_at, done_at, saved_at
                 FROM article
                 LEFT JOIN item_state ON article_id = article.id AND deleted_at IS NULL
                 WHERE article.id = ?1",
            )?
            .query_row([Id(id)], |row| {
                // A damaged time still tells that the user did it.
                let mut time = |column| -> rusqlite::Result<_> {
                    let time = readable(row.get::<_, Option<Time>>(column))?;
                    is_damaged |= time.is_none();
                    Ok(time.unwrap_or(Some(Time(now))).map(|time| time.0))
                };
                Ok(State {
                    read_at: time(0)?,
                    done_at: time(1)?,
                    saved_at: time(2)?,
                })
            })
            .optional()?
            .ok_or(StoreError::NotFound)?;
        let mut state = before;
        change(&mut state, now);
        if state == before && !is_damaged {
            return Ok(());
        }
        tx.prepare_cached(
            "INSERT INTO item_state (
                 id, article_id, read_at, done_at, saved_at, updated_at, device_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT id FROM device))
             ON CONFLICT (article_id) DO UPDATE SET
                 read_at = excluded.read_at,
                 done_at = excluded.done_at,
                 saved_at = excluded.saved_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 is_old = is_old AND deleted_at IS NULL,
                 deleted_at = NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Id(id),
            state.read_at.map(Time),
            state.done_at.map(Time),
            state.saved_at.map(Time),
            Time(now)
        ])?;
        tx.commit()?;
        Ok(())
    }
}

/// What tells whether the new articles of a feed are news.
pub(super) struct Arrival {
    /// When the user added the feed. `None` for one from before this was stored: all of it is news.
    added_at: Option<Timestamp>,
    /// Whether the feed has no articles yet.
    is_first: bool,
}

impl Arrival {
    pub fn of(conn: &Connection, feed: Uuid) -> rusqlite::Result<Arrival> {
        let added_at = conn
            .prepare_cached("SELECT added_at FROM subscription WHERE feed_id = ?1")?
            .query_row([Id(feed)], |row| or_missing(row, 0))
            .optional()?;
        let has_items = conn
            .prepare_cached("SELECT 1 FROM item WHERE feed_id = ?1")?
            .exists([Id(feed)])?;
        Ok(Arrival {
            added_at: added_at.flatten().map(|Time(at)| at),
            is_first: !has_items,
        })
    }

    pub fn is_old(&self, article: &Metadata) -> bool {
        let date = article.published.as_ref().or(article.updated.as_ref());
        self.added_at.is_some_and(|added_at| match date {
            Some(date) => date.value.at < added_at - NEWS,
            None => self.is_first,
        })
    }
}

/// Marks a new article as old.
pub(super) fn mark_old(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (id, article_id, is_old, updated_at, device_id)
         VALUES (?1, ?2, 1, ?3, (SELECT id FROM device))",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(article),
        Time(Timestamp::now())
    ])?;
    Ok(())
}

/// Takes back that an article was read and done, because it is about something else now. What the
/// user saved stays saved.
pub(super) fn reopen(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE item_state SET
             read_at = NULL, done_at = NULL, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(article), Time(Timestamp::now())])?;
    Ok(())
}

/// Adds the states of an article to those of another one, which now stands for both. The older time
/// of two is kept, and the story is old only when both are. What is left is only whether the first
/// one is old by itself.
pub(super) fn give(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (
             id, article_id, read_at, done_at, saved_at, is_old, updated_at, device_id
         )
         SELECT ?1, ?3, min(read_at), min(done_at), min(saved_at),
             count(*) = 2 AND min(is_old), ?4, (SELECT id FROM device)
         FROM item_state WHERE article_id IN (?2, ?3) AND deleted_at IS NULL
         HAVING count(*) > 0
         ON CONFLICT (article_id) DO UPDATE SET
             read_at = excluded.read_at,
             done_at = excluded.done_at,
             saved_at = excluded.saved_at,
             is_old = excluded.is_old,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(from),
        Id(to),
        Time(Timestamp::now())
    ])?;
    tx.prepare_cached(
        "UPDATE item_state SET
             read_at = NULL, done_at = NULL, saved_at = NULL, updated_at = ?2,
             device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(from), Time(Timestamp::now())])?;
    Ok(())
}

/// Gives an article the states of the lead that stood for it. It is old when all that it stands for
/// now are by themselves, so the group has to be changed before.
pub(super) fn copy(tx: &Transaction, lead: Uuid, to: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (
             id, article_id, read_at, done_at, saved_at, is_old, updated_at, device_id
         )
         SELECT ?1, ?3, read_at, done_at, saved_at,
             NOT EXISTS (
                 SELECT 1 FROM article
                 LEFT JOIN item_state AS own
                     ON own.article_id = article.id AND own.deleted_at IS NULL
                 WHERE (article.id = ?3 OR article.lead_id = ?3) AND NOT ifnull(own.is_old, 0)
             ),
             ?4, (SELECT id FROM device)
         FROM item_state WHERE article_id = ?2 AND deleted_at IS NULL
         ON CONFLICT (article_id) DO UPDATE SET
             read_at = excluded.read_at,
             done_at = excluded.done_at,
             saved_at = excluded.saved_at,
             is_old = excluded.is_old,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(lead),
        Id(to),
        Time(Timestamp::now())
    ])?;
    // So that the images of a saved story stay with each part of it.
    tx.prepare_cached(
        "INSERT INTO image_use (article_id, key)
         SELECT ?2, key FROM image_use WHERE article_id = ?1
         ON CONFLICT DO NOTHING",
    )?
    .execute([Id(lead), Id(to)])?;
    Ok(())
}
