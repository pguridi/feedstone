//! How far the user heard each episode. The place belongs to the story, so to its lead.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, merge, not_found, or_missing};

impl Store {
    /// How many seconds of an article the user heard, any article of its story. 0 when there is no
    /// position.
    pub fn position(&self, article: Uuid) -> Result<u32, StoreError> {
        let conn = self.conn();
        let lead = merge::lead(&conn, article)?;
        let seconds: Option<u32> = conn
            .prepare_cached(
                "SELECT seconds FROM article
                 LEFT JOIN listening ON article_id = article.id AND deleted_at IS NULL
                 WHERE article.id = ?1",
            )?
            .query_row([Id(lead)], |row| or_missing(row, 0))
            .optional()?
            .ok_or(StoreError::NotFound)?;
        Ok(seconds.unwrap_or(0))
    }

    pub fn set_position(&self, article: Uuid, seconds: u32) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let lead = merge::lead(&tx, article)?;
        tx.prepare_cached(
            "INSERT INTO listening (id, article_id, seconds, heard_at, updated_at, device_id)
             VALUES (?1, ?2, ?3, ?4, ?4, (SELECT id FROM device))
             ON CONFLICT (article_id) DO UPDATE SET
                 seconds = excluded.seconds,
                 heard_at = excluded.heard_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Id(lead),
            seconds,
            Time(Timestamp::now())
        ])
        .map_err(not_found)?;
        tx.commit()?;
        Ok(())
    }
}

/// Moves the position of an article to the one that stands for it now, unless that one was heard
/// later. The row that gets it changes now, or a sync would not see it.
pub(super) fn hand_over(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO listening (id, article_id, seconds, heard_at, updated_at, device_id)
         SELECT ?1, ?3, seconds, heard_at, ?4, (SELECT id FROM device)
         FROM listening WHERE article_id = ?2 AND deleted_at IS NULL
         ON CONFLICT (article_id) DO UPDATE SET
             seconds = excluded.seconds,
             heard_at = excluded.heard_at,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL
         WHERE deleted_at IS NOT NULL OR heard_at < excluded.heard_at",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(from),
        Id(to),
        Time(Timestamp::now())
    ])?;
    forget(tx, from)
}

/// Takes the position of an article away.
pub(super) fn forget(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE listening SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(article), Time(Timestamp::now())])?;
    Ok(())
}
