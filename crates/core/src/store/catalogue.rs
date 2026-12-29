//! What the user did with the feeds of the catalogue.

use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use rusqlite::OptionalExtension;
use url::Url;
use uuid::Uuid;

use super::articles::metadata;
use super::feeds::time;
use super::{ContentSource, Id, Link, Store, StoreError, collect_readable, or_missing};
use crate::catalogue::{CatalogueFeed, at_address, checked, leading_to, of_site};
use crate::settings::ReadingLanguage;

/// What is known on this computer about a feed of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The user follows it, as the feed with this ID. Also when it stopped, which its own row says.
    Followed(Uuid),
    /// It was removed after it had stopped here, and the project has not checked the catalogue since.
    Hidden,
    /// The user follows no feed of the catalogue from this site, but this other one. Only the first
    /// feed of the site has it, and only when all of them have the same main topic.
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
        Ok(marks(&self.known_feeds()?))
    }

    /// The feed of the catalogue that can best take the place of a dead one: another one of its site,
    /// first in the same language, then one that the user does not follow yet. None that stopped here.
    pub fn replacement(&self, dead: Uuid) -> Result<Option<&'static CatalogueFeed>, StoreError> {
        let known = self.known_feeds()?;
        let row = known.iter().find(|row| row.id == dead);
        let row = row.ok_or(StoreError::NotFound)?;
        self.best_of(row, others(row), &known, &marks(&known))
    }

    /// The same for each feed that stopped and is followed, where there is one.
    pub fn replacements(&self) -> Result<HashMap<Uuid, &'static CatalogueFeed>, StoreError> {
        let known = self.known_feeds()?;
        let stopped = known
            .iter()
            .filter(|row| row.is_followed && row.stopped_at.is_some());
        let with_others = stopped.map(|row| (row, others(row)));
        let with_others: Vec<_> = with_others.filter(|(_, all)| !all.is_empty()).collect();
        // The marks take the longest, and few sites have several feeds.
        if with_others.is_empty() {
            return Ok(HashMap::new());
        }
        let marks = marks(&known);
        let mut found = HashMap::new();
        for (row, others) in with_others {
            let best = self.best_of(row, others, &known, &marks)?;
            found.extend(best.map(|best| (row.id, best)));
        }
        Ok(found)
    }

    /// The best of `others` in the place of this feed.
    fn best_of(
        &self,
        row: &KnownFeed,
        mut others: Vec<&'static CatalogueFeed>,
        known: &[KnownFeed],
        marks: &HashMap<&'static str, Mark>,
    ) -> Result<Option<&'static CatalogueFeed>, StoreError> {
        let mark = |feed: &CatalogueFeed| marks.get(&*feed.id).copied();
        let works = |feed: &CatalogueFeed| match mark(feed) {
            Some(Mark::Hidden) => false,
            Some(Mark::Followed(id)) => known
                .iter()
                .any(|row| row.id == id && row.stopped_at.is_none()),
            _ => true,
        };
        others.retain(|feed| works(feed));
        let language = match at_address(&row.url) {
            Some(own) => Some(own.language),
            None if others.len() > 1 => self.language_of(row.id)?,
            None => None,
        };
        // Of equal ones, the first.
        Ok(others.into_iter().min_by_key(|feed| {
            let is_followed = matches!(mark(feed), Some(Mark::Followed(_)));
            (Some(feed.language) != language, is_followed)
        }))
    }

    /// The language of the newest article of a feed, if it is one that the catalogue has.
    fn language_of(&self, feed: Uuid) -> Result<Option<ReadingLanguage>, StoreError> {
        let conn = self.conn();
        let newest = conn
            .query_row(
                "SELECT article_id FROM item WHERE feed_id = ?1 ORDER BY id DESC LIMIT 1",
                [Id(feed)],
                |row| row.get(0),
            )
            .optional()?;
        let Some(Id(article)) = newest else {
            return Ok(None);
        };
        let facts = metadata(&conn, article, ContentSource::Feed)?;
        let language = facts.and_then(|(_, facts)| facts.language);
        Ok(language.and_then(|language| ReadingLanguage::of(&language.value)))
    }

    /// The feeds that the user follows or followed.
    fn known_feeds(&self) -> Result<Vec<KnownFeed>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, site, deleted_at IS NULL AS is_followed, stopped_at
             FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id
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

/// The other feeds of the catalogue from the site of this one.
fn others(row: &KnownFeed) -> Vec<&'static CatalogueFeed> {
    let own = at_address(&row.url);
    let site = row.site.as_ref().or(own.map(|feed| &feed.site));
    let all = of_site(site.unwrap_or(&row.url)).iter().copied();
    all.filter(|feed| own.is_none_or(|own| own.id != feed.id))
        .collect()
}

fn marks(known: &[KnownFeed]) -> HashMap<&'static str, Mark> {
    let mut marks = HashMap::new();
    // Removed, but not because they had stopped.
    let mut worked = HashSet::new();
    let mut others = vec![];
    for row in known {
        match at_address(&row.url) {
            // Several rows can have spellings of one address.
            Some(feed) if row.is_followed => {
                marks.insert(feed.id.as_str(), Mark::Followed(row.id));
            }
            Some(feed) => match row.stopped_at {
                None => {
                    worked.insert(feed.id.as_str());
                }
                Some(at) if at > checked() => {
                    marks.entry(&feed.id).or_insert(Mark::Hidden);
                }
                Some(_) => {}
            },
            None if row.is_followed => match leading_to(&row.url) {
                // Once that address stopped, the one of the catalogue can take its place.
                Some(feed) if row.stopped_at.is_none() => {
                    marks.insert(feed.id.as_str(), Mark::Followed(row.id));
                }
                _ => others.push((row.id, row.site.as_ref().unwrap_or(&row.url))),
            },
            None => {}
        }
    }
    marks.retain(|id, mark| *mark != Mark::Hidden || !worked.contains(id));
    for (id, site) in others {
        let feeds = of_site(site);
        // With several subjects, nobody knows which of them this feed has.
        if let Some(first) = feeds.first()
            && feeds.iter().all(|feed| feed.topics[0] == first.topics[0])
            && feeds.iter().all(|feed| !marks.contains_key(&*feed.id))
        {
            marks.insert(&first.id, Mark::SameSite(id));
        }
    }
    marks
}

/// Its address may hold a private token.
struct KnownFeed {
    id: Uuid,
    url: Url,
    site: Option<Url>,
    is_followed: bool,
    stopped_at: Option<Timestamp>,
}
