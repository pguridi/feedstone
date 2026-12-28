//! A look at a feed that nobody follows yet: only titles, and nothing is stored.

use std::cmp::Reverse;
use std::sync::Arc;

use jiff::Timestamp;
use url::Url;

use super::refresh::{Refresher, is_paused};
use super::subscribe::NoFeed;
use super::{Asker, PipelineError, blocking, successful};
use crate::blocks::plain_text;
use crate::extract::metadata::{date_of, sort_date};
use crate::fetch::FetchError;
use crate::sources::{ParsedFeed, ParsedItem, is_closed_page};
use crate::store::{StoreError, is_spelling_of, start_of_descriptions, start_of_words};

/// How many entries a look has.
const MAX_ENTRIES: usize = 5;

/// What a feed has now. All of it is outside content, as plain text.
pub struct Look {
    /// The address that was asked, which may hold a secret.
    pub url: Url,
    /// Empty when the feed has none.
    pub title: String,
    /// The newest first.
    pub entries: Vec<LookEntry>,
}

pub struct LookEntry {
    /// The title or, without one, the first words, of at most 200 characters. Empty when it has neither.
    pub title: String,
    /// Never in the future.
    pub published: Option<Timestamp>,
}

impl Refresher {
    /// Asks a feed once for its newest entries. Only at a public address, whatever the user allowed for
    /// a feed that they follow. A pause that the host wants holds here, though the user clicked: they
    /// can click on many feeds of one host.
    pub async fn look(&self, feed: &Url) -> Result<Look, PipelineError> {
        self.look_at(feed).await.map_err(|(error, _)| error)
    }

    /// The same, but whatever answered instead of a feed comes with the error.
    pub(super) async fn look_at(&self, feed: &Url) -> Result<Look, NoFeed> {
        let failed = |error: PipelineError| (error, None);
        if is_closed_page(feed) {
            return Err(failed(PipelineError::PagesNotAllowed));
        }
        // As for a page: nobody is asked, and the last answer still holds.
        let paused = || failed(FetchError::Status(429).into());
        if blocking(|| self.wants_pause(feed)).map_err(|error| failed(error.into()))? {
            return Err(paused());
        }
        let asker = Asker {
            clicked: None,
            ..Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store)
        };
        let source = self.sources.of(feed);
        let turn = asker.turn(source, feed).await;
        let asked = asker.ask_unless_paused(turn, source.plan(feed)).await;
        let (answer, mut turn) = asked.ok_or_else(paused)?;
        let answer = answer.and_then(successful);
        let answer = Arc::new(answer.map_err(|error| failed(error.into()))?);
        match asker.read(feed, &answer, &mut turn).await {
            Ok(parsed) => Ok(blocking(|| {
                Look::new(feed.clone(), parsed, Timestamp::now())
            })),
            Err(error) => Err((error.into(), Some(answer))),
        }
    }

    /// Whether the feed is followed, in any spelling of its address, and its server asked for a pause,
    /// maybe before the app started.
    pub(super) fn wants_pause(&self, link: &Url) -> Result<bool, StoreError> {
        let now = Timestamp::now();
        let feeds = self.store.feeds()?.into_iter();
        let mut same = feeds.filter(|feed| is_spelling_of(&feed.url, link));
        // As in a refresh, a state that cannot be read keeps nobody from asking.
        Ok(same.any(|feed| is_paused(&self.store.fetch_state(feed.id).unwrap_or_default(), now)))
    }
}

impl Look {
    fn new(url: Url, feed: ParsedFeed, now: Timestamp) -> Look {
        let mut items = feed.items;
        // As in the lists, where an entry without a date counts as new.
        items.sort_by_key(|item| Reverse(sort_date(&item.metadata, now)));
        items.truncate(MAX_ENTRIES);
        Look {
            url,
            title: start_of_words(&feed.title).unwrap_or_default(),
            entries: items.iter().map(|item| LookEntry::new(item, now)).collect(),
        }
    }
}

impl LookEntry {
    fn new(item: &ParsedItem, now: Timestamp) -> LookEntry {
        let title = item.metadata.title.as_ref();
        let title = title
            .and_then(|title| start_of_words(&title.value))
            .or_else(|| start_of_words(&plain_text(&item.blocks)))
            .or_else(|| start_of_descriptions(&item.blocks));
        LookEntry {
            title: title.unwrap_or_default(),
            published: date_of(&item.metadata).map(|date| date.min(now)),
        }
    }
}
