//! How many articles are unread.

use std::collections::HashMap;

use rusqlite::Connection;
use uuid::Uuid;

use super::forest::Forest;
use super::{Id, Store, StoreError, collect_readable, readable};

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
        let mut conn = self.counts();
        // One view of the database for all that follows.
        let tx = conn.transaction()?;
        let mut unread = Unread {
            unchecked: tx.query_row(
                "SELECT count(*) FROM subscription
                 WHERE deleted_at IS NULL AND feed_id NOT IN (SELECT feed_id FROM fetch_state)",
                [],
                |row| row.get(0),
            )?,
            ..Unread::default()
        };
        let mut folders_of: HashMap<_, Vec<_>> = HashMap::new();
        for (folder, feeds) in Forest::load(&tx)?.feeds_of_folders() {
            unread.folders.insert(folder, 0);
            for feed in feeds {
                folders_of.entry(feed).or_default().push(folder);
            }
        }
        let mut statement =
            tx.prepare_cached("SELECT feed_id FROM subscription WHERE deleted_at IS NULL")?;
        let feeds = statement.query_map([], |row| Ok((row.get::<_, Id>(0)?.0, 0)))?;
        unread.feeds = collect_readable(feeds)?.0.into_iter().collect();

        // A feed can stand in thousands of folders, so these are not gone through for each story.
        let mut stories: HashMap<_, u32> = HashMap::new();
        for mut feeds in unread_stories(&tx)?.into_values() {
            feeds.sort_unstable();
            *stories.entry(feeds).or_default() += 1;
        }
        for (feeds, stories) in stories {
            let mut folders: Vec<&Uuid> = vec![];
            for feed in &feeds {
                if let Some(count) = unread.feeds.get_mut(feed) {
                    *count += stories;
                    folders.extend(folders_of.get(feed).into_iter().flatten());
                }
            }
            if feeds.len() > 1 {
                folders.sort_unstable();
                folders.dedup();
            }
            for folder in folders {
                *unread.folders.entry(*folder).or_default() += stories;
            }
        }
        Ok(unread)
    }
}

/// The feeds of each story that is unread, also those that were removed.
fn unread_stories(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Vec<Uuid>>> {
    let mut statement = conn.prepare_cached(
        "SELECT feed_id, ifnull(lead_id, article.id) AS lead
         FROM item JOIN article ON article.id = article_id
         WHERE NOT EXISTS (
             SELECT 1 FROM item_state
             WHERE article_id = ifnull(article.lead_id, article.id) AND deleted_at IS NULL
                 AND (read_at IS NOT NULL OR done_at IS NOT NULL OR is_old)
         )",
    )?;
    let mut rows = statement.query([])?;
    let mut stories: HashMap<_, Vec<_>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let ids = row.get(0).and_then(|Id(feed)| Ok((feed, row.get(1)?)));
        let Some((feed, Id(lead))) = readable(ids)? else {
            continue;
        };
        let feeds = stories.entry(lead).or_default();
        // A story can have several items of one feed.
        if !feeds.contains(&feed) {
            feeds.push(feed);
        }
    }
    Ok(stories)
}
