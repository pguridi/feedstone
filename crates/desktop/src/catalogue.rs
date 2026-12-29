//! The catalogue as the UI gets it, and following its feeds. Only following asks a site.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use feedstone_core::{
    catalogue::{feeds, icons, topics},
    settings::{ReadingLanguage, Settings},
    store::Mark,
    suggest::suggest,
};
use jiff::Timestamp;

use crate::{
    api::{Catalogue, CatalogueFeed, CatalogueTopic, ErrorCode, Suggestion},
    backend::Backend,
    moving::unnamed,
    texts,
};

/// The suggestions stay the same for a week.
fn week_of(now: Timestamp) -> i64 {
    now.as_second().div_euclid(7 * 24 * 60 * 60)
}

impl CatalogueTopic {
    /// The whole list, in its order.
    pub fn all() -> Vec<CatalogueTopic> {
        let topics = topics().iter().map(|topic| CatalogueTopic {
            id: &topic.id,
            parent: topic.parent.as_deref(),
            name: &topic.name,
        });
        topics.collect()
    }
}

impl Backend {
    pub fn catalogue(&self) -> Result<Catalogue, ErrorCode> {
        let marks = self.store.catalogue_marks()?;
        let reading = reading(self.store.settings()?);
        let shown = feeds()
            .iter()
            .map(|feed| (feed, marks.get(&*feed.id)))
            .filter(|(_, mark)| !matches!(mark, Some(Mark::Hidden)));
        let feeds = shown.map(|(feed, mark)| {
            let (followed, has_new_owner) = match mark {
                Some(Mark::Followed {
                    feed,
                    has_new_owner,
                }) => (Some(feed.to_string()), *has_new_owner),
                _ => (None, false),
            };
            CatalogueFeed {
                id: &feed.id,
                title: &feed.title,
                host: feed.site.host_str().unwrap_or_default(),
                description: &feed.description,
                topics: &feed.topics,
                language: feed.language,
                country: feed.country.as_deref(),
                kind: feed.kind,
                rhythm: feed.rhythm,
                text: feed.text,
                first_run: feed.first_run,
                followed,
                // The one that ships is that of the old owner.
                icon: icons::name_for(&feed.id).filter(|_| !has_new_owner),
            }
        });
        Ok(Catalogue {
            topics: CatalogueTopic::all(),
            feeds: feeds.collect(),
            suggestions: suggestions(&marks, &reading),
        })
    }

    /// Follows these feeds at the top level, and tells how many are new. Unknown IDs are left out.
    pub fn follow_catalogue(self: &Arc<Self>, ids: &[String]) -> Result<u32, ErrorCode> {
        let ids: HashSet<_> = ids.iter().map(String::as_str).collect();
        let marks = self.store.catalogue_marks()?;
        let new: Vec<_> = feeds()
            .iter()
            .filter(|feed| ids.contains(&*feed.id))
            // Its address may be stored in another spelling, which would make it a second feed.
            .filter(|feed| !matches!(marks.get(&*feed.id), Some(Mark::Followed { .. })))
            .map(|feed| unnamed(&feed.url))
            .collect();
        if new.is_empty() {
            return Ok(0);
        }
        Ok(self.add_all(&new)?.added)
    }
}

/// The languages that the user reads, or else that of the app, which is also what Discover shows at
/// first.
fn reading(settings: Settings) -> Vec<ReadingLanguage> {
    if !settings.reading.is_empty() {
        return settings.reading;
    }
    let own = ReadingLanguage::of(texts::current(settings.language));
    vec![own.unwrap_or(ReadingLanguage::En)]
}

fn suggestions(marks: &HashMap<&str, Mark>, reading: &[ReadingLanguage]) -> Vec<Suggestion> {
    let ids = marks.keys().copied();
    let (followed, hidden) = ids.partition(|id| marks[id].feed().is_some());
    let week = week_of(Timestamp::now());
    let found = suggest(feeds(), &followed, &hidden, reading, week);
    let because = |id| Some(marks.get(id)?.feed()?.to_string());
    found
        .into_iter()
        .map(|one| Suggestion {
            id: one.id,
            because: one.because.into_iter().filter_map(because).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_week_has_seven_days() {
        let start = 2_973 * 7 * 24 * 60 * 60;
        let week = |days: i64, seconds: i64| {
            let at = start + days * 24 * 60 * 60 + seconds;
            week_of(Timestamp::from_second(at).unwrap())
        };
        assert_eq!([week(0, 0), week(3, 0), week(7, -1)], [2_973; 3]);
        assert_eq!([week(0, -1), week(7, 0)], [2_972, 2_974]);
    }
}
