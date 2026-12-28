//! Queries for the image cache. The images themselves are files: see `crate::images`.

use jiff::Timestamp;
use rusqlite::{TransactionBehavior, params};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, merge, not_found};
use crate::images::ImageKey;

impl Store {
    /// Whether an image is stored. If so, remembers that the article uses it.
    pub(crate) fn use_image(&self, article: Uuid, key: ImageKey) -> Result<bool, StoreError> {
        let conn = self.conn();
        let stored = conn
            .prepare_cached("SELECT 1 FROM image_cache WHERE key = ?1")?
            .exists([key])?;
        if stored {
            conn.prepare_cached(
                "INSERT INTO image_use (article_id, key) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            )?
            .execute(params![Id(merge::lead(&conn, article)?), key])
            .map_err(not_found)?;
        }
        Ok(stored)
    }

    pub(crate) fn save_image(&self, key: ImageKey, now: Timestamp) -> Result<(), StoreError> {
        self.conn()
            .prepare_cached(
                "INSERT INTO image_cache (key, fetched_at) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET fetched_at = excluded.fetched_at",
            )?
            .execute(params![key, Time(now)])?;
        Ok(())
    }

    /// Forgets the images fetched before a time, except those of saved articles, and returns all
    /// that are left. An article may have got some before it became part of a saved story.
    pub(crate) fn expire_images(&self, before: Timestamp) -> Result<Vec<ImageKey>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM image_cache
             WHERE fetched_at < ?1 AND key NOT IN (
                 SELECT key FROM image_use
                 WHERE article_id IN (
                     SELECT article_id FROM item_state
                     WHERE saved_at IS NOT NULL AND deleted_at IS NULL
                     UNION ALL
                     SELECT article.id
                     FROM item_state JOIN article ON lead_id = article_id
                     WHERE saved_at IS NOT NULL AND deleted_at IS NULL
                 )
             )",
            [Time(before)],
        )?;
        let left = tx
            .prepare("SELECT key FROM image_cache")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        tx.commit()?;
        Ok(left)
    }
}
