//! What the user did with each article.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, readable};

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
