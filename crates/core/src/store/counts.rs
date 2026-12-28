//! How many articles are unread.

use std::collections::HashMap;

use uuid::Uuid;

use super::{Id, Store, StoreError};

/// Articles that are neither read nor done, and were news when they arrived.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unread {
    /// For each feed that the user is subscribed to.
    pub feeds: HashMap<Uuid, u32>,
    /// For each folder, with the folders inside it. An article counts once.
    pub folders: HashMap<Uuid, u32>,
    /// Feeds that were never asked, whatever the answer.
    pub unchecked: u32,
}

impl Store {
    pub fn unread(&self) -> Result<Unread, StoreError> {
        let conn = self.counts();
        let mut statement = conn.prepare_cached(
            "SELECT feed_id, (
                 SELECT count(DISTINCT item.article_id)
                 FROM item
                 JOIN article ON article.id = item.article_id
                 LEFT JOIN item_state
                     ON item_state.article_id = ifnull(article.lead_id, article.id)
                     AND item_state.deleted_at IS NULL
                 WHERE item.feed_id = subscription.feed_id
                     AND read_at IS NULL AND done_at IS NULL AND NOT ifnull(is_old, 0)
             )
             FROM subscription
             WHERE deleted_at IS NULL",
        )?;
        let feeds = statement.query_map([], |row| Ok((row.get::<_, Id>(0)?.0, row.get(1)?)))?;
        Ok(Unread {
            feeds: feeds.collect::<Result<_, _>>()?,
            ..Unread::default()
        })
    }
}
