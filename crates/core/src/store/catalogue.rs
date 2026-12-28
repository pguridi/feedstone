//! What the user did with the feeds of the catalogue.

use std::collections::HashMap;

use jiff::Timestamp;
use url::Url;
use uuid::Uuid;

use super::feeds::time;
use super::{Id, Link, Store, StoreError, collect_readable, or_missing};
use crate::catalogue::{at_address, checked, of_site};

/// What is known on this computer about a feed of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The user follows it, as the feed with this ID. Also when it stopped, which its own row says.
    Followed(Uuid),
    /// It was removed after it had stopped here, and the project has not checked the catalogue since.
    Hidden,
    /// The user follows no feed of the catalogue from this site, but this other one. Only the first
    /// feed of the site has it.
    SameSite(Uuid),
}

impl Mark {
    /// The feed that the user follows there.
    pub fn feed(self) -> Option<Uuid> {
        match self {
            Mark::Followed(feed) | Mark::SameSite(feed) => Some(feed),
            Mark::Hidden => None,
        }
    }
}

impl Store {
    /// The marks of the feeds of the catalogue, by their IDs. Most have none.
    pub fn catalogue_marks(&self) -> Result<HashMap<&'static str, Mark>, StoreError> {
        let mut marks = HashMap::new();
        let mut others = vec![];
        for row in self.known_feeds()? {
            match at_address(&row.url) {
                // Several rows can have spellings of one address.
                Some(feed) if row.is_followed => {
                    marks.insert(feed.id.as_str(), Mark::Followed(row.id));
                }
                Some(feed) if row.stopped_at.is_some_and(|at| at > checked()) => {
                    marks.entry(&feed.id).or_insert(Mark::Hidden);
                }
                None if row.is_followed => others.push((row.id, row.site.unwrap_or(row.url))),
                _ => {}
            }
        }
        for (id, site) in others {
            let feeds = of_site(&site);
            let is_marked = |id: &str| marks.contains_key(id);
            let is_there = |id: &str| marks.get(id).is_some_and(|mark| *mark != Mark::Hidden);
            if feeds.iter().any(|feed| is_there(&feed.id)) {
                continue;
            }
            if let Some(feed) = feeds.iter().find(|feed| !is_marked(&feed.id)) {
                marks.insert(&feed.id, Mark::SameSite(id));
            }
        }
        Ok(marks)
    }

    /// The feeds that can give a mark. The database is free again before these are compared.
    fn known_feeds(&self) -> Result<Vec<KnownFeed>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, site, deleted_at IS NULL AS is_followed, stopped_at
             FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id
             WHERE deleted_at IS NULL OR stopped_at IS NOT NULL
             ORDER BY feed.id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(KnownFeed {
                id: row.get::<_, Id>("id")?.0,
                url: row.get::<_, Link>("url")?.0,
                site: or_missing(row, "site")?.map(|Link(site)| site),
                is_followed: row.get("is_followed")?,
                stopped_at: time(row, "stopped_at")?,
            })
        })?;
        Ok(collect_readable(rows)?.0)
    }
}

/// Its address may hold a private token.
struct KnownFeed {
    id: Uuid,
    url: Url,
    site: Option<Url>,
    is_followed: bool,
    stopped_at: Option<Timestamp>,
}
