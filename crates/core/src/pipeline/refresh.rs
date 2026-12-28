//! Fetching a feed again, and when.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::civil::Date;
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;

use super::{Pace, PipelineError, blocking, read_feed, subscribe};
use crate::blocks::plain_text;
use crate::extract::metadata::{same_site, web_link};
use crate::extract::tags::clean_tags;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::{FeedSource, ParsedFeed, Source, Sources};
use crate::store::{FeedError, FetchState, NewItem, Saved, Store, StoreError};

/// Between two fetches of a feed that works, and after its first failure.
const INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Before trying again when no feed could be reached.
const OFFLINE_WAIT: Duration = Duration::from_secs(5 * 60);
/// The longest wait, whatever the server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The least time between two calls of `news` during a refresh.
const TELL: Duration = Duration::from_secs(3);

/// Which feeds to refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Due,
    /// The user asked. Only a pause that a server asked for still holds.
    All,
}

/// Keeps all feeds up to date. An app has one.
pub struct Refresher {
    store: Arc<Store>,
    fetcher: Arc<Fetcher>,
    sources: Arc<Sources>,
    pace: Arc<Pace>,
    /// When each feed was last fetched. A refresh holds it, so one runs at a time.
    last: Mutex<HashMap<Uuid, Instant>>,
}

impl Refresher {
    pub fn new(
        store: Arc<Store>,
        fetcher: Arc<Fetcher>,
        sources: Arc<Sources>,
        pace: Arc<Pace>,
    ) -> Refresher {
        Refresher {
            store,
            fetcher,
            sources,
            pace,
            last: Mutex::default(),
        }
    }

    /// Refreshes feeds and closes the day. A feed that fails keeps its error for the list of feeds.
    /// `day` gives the local day of the moment when the refresh begins. `news` is called at most
    /// every 3 seconds while articles arrive, and not at the end.
    ///
    /// For now it fetches one feed after another, and the app has its own loop.
    pub async fn refresh(
        &self,
        which: Which,
        day: impl Fn(Timestamp) -> Date,
        news: impl Fn(),
    ) -> Result<(), StoreError> {
        let asked = Instant::now();
        let mut last = self.last.lock().await;
        let now = Timestamp::now();
        let day = day(now);
        let mut told = Instant::now();
        for feed in self.store.feeds()? {
            let state = self.store.fetch_state(feed.id).unwrap_or_default();
            // Another refresh may have fetched it while this one waited.
            let is_fresh = last.get(&feed.id).is_some_and(|at| *at >= asked);
            let is_wanted = which == Which::All || is_due(&state, now);
            if is_fresh || is_paused(&state, now) || !is_wanted {
                continue;
            }
            let turn = self
                .pace
                .turn(&feed.url, Some(self.sources.of(&feed.url)))
                .await;
            last.insert(feed.id, Instant::now());
            // The store keeps the error.
            let refreshed = refresh(feed.id, &self.fetcher, &self.store).await;
            drop(turn);
            let is_news = refreshed.is_ok_and(|new| new.created + new.updated > 0);
            if is_news && told.elapsed() >= TELL {
                told = Instant::now();
                news();
            }
        }
        self.store.close_day(day)
    }

    /// The turn to refresh, or `None` while a refresh runs. Adding a feed that is already there holds
    /// it.
    pub fn try_start(&self) -> Option<impl Drop + '_> {
        self.last.try_lock().ok()
    }

    /// Waits for the refresh that runs, and keeps others from starting while the result lives.
    pub async fn wait(&self) -> impl Drop + '_ {
        self.last.lock().await
    }

    /// Subscribes to the feed behind a link. `allowed` is the host and port on a private network that
    /// the user confirmed for it. For now nothing makes use of it, so such a feed is still refused.
    pub async fn subscribe(
        &self,
        link: &Url,
        _allowed: Option<(String, u16)>,
    ) -> Result<Uuid, PipelineError> {
        subscribe(link, &self.fetcher, &self.store).await
    }
}

/// How many entries of a feed were new, changed or the same. All are zero when the server says
/// that nothing changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refresh {
    pub created: u32,
    pub updated: u32,
    pub unchanged: u32,
}

/// Fetches a feed now and saves what changed. The caller decides when: see `is_due`.
pub async fn refresh(feed: Uuid, f: &Fetcher, s: &Store) -> Result<Refresh, PipelineError> {
    let link = s.feed(feed)?.ok_or(StoreError::NotFound)?.url;
    let state = s.fetch_state(feed)?;
    let request = Request {
        etag: state.etag.clone(),
        last_modified: state.last_modified.clone(),
        ..FeedSource.plan(&link)
    };
    let answer = f.get(request).await.map_err(PipelineError::from);
    let asked = answer.as_ref().ok().and_then(|answer| answer.retry_after);
    let refreshed = match answer {
        Ok(response) if response.status == 304 => {
            s.finish_fetch(feed, &state, scheduled(state.clone(), None, asked))?;
            return Ok(Refresh::default());
        }
        Ok(response) => match read_feed(response).await {
            Ok((parsed, response)) => save_feed(feed, &link, &state, parsed, &response, s),
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    if let Err(error) = &refreshed {
        s.finish_fetch(
            feed,
            &state,
            scheduled(state.clone(), Some(error.into()), asked),
        )?;
    }
    refreshed
}

/// Whether it is time to fetch a feed again.
pub fn is_due(state: &FetchState, now: Timestamp) -> bool {
    has_come(state.next_at, now)
}

/// Whether the server of a feed asked for a pause that has not ended. Then nobody may fetch it.
pub fn is_paused(state: &FetchState, now: Timestamp) -> bool {
    !has_come(state.paused_until, now)
}

/// No wait is longer than a day, so a later time was set while the clock was wrong.
fn has_come(time: Option<Timestamp>, now: Timestamp) -> bool {
    time.is_none_or(|time| time <= now || time > now + MAX_WAIT)
}

/// Whether a refresh got any answer from the feed's server. Without one, either the server or this
/// computer is offline.
pub fn was_reached(refreshed: &Result<Refresh, PipelineError>) -> bool {
    let unreached = [FetchError::Network, FetchError::Timeout];
    !matches!(refreshed, Err(PipelineError::Fetch(error)) if unreached.contains(error))
}

/// Takes back the failure that `refresh` has just stored for a feed that was not reached, because no
/// other feed was either: this computer is offline. The error stays, and the feed is due again soon.
pub fn forgive_failure(feed: Uuid, s: &Store) -> Result<(), StoreError> {
    let state = s.fetch_state(feed)?;
    let state = FetchState {
        failures: state.failures.saturating_sub(1),
        next_at: Some(after(OFFLINE_WAIT)),
        ..state
    };
    s.set_fetch_state(feed, &state)
}

/// Saves the items, and then when to fetch again. `link` is the feed's own, before redirects, and
/// `started` the state that the fetch started from.
pub(super) fn save_feed(
    feed: Uuid,
    link: &Url,
    started: &FetchState,
    parsed: ParsedFeed,
    response: &Response,
    s: &Store,
) -> Result<Refresh, PipelineError> {
    // They describe the copy of the site that answered, and only the feed's own gets them back.
    let mut can_skip = response.final_url.origin() == link.origin();
    let mut counts = Refresh::default();
    // Only the site, because the rest of the address may be private.
    let origin = web_link(&response.final_url, "/");
    blocking(|| {
        // First, so that no page is fetched in between.
        s.set_no_pages(feed, parsed.no_pages)?;
        let items = parsed.items.into_iter().map(|item| NewItem {
            feed_id: feed,
            item_key: item.key,
            link: item.link,
            metadata: item.metadata,
            tags: clean_tags(item.raw_tags),
            text: plain_text(&item.blocks),
            blocks: item.blocks,
            is_excerpt: item.is_excerpt,
            lacks_pictures: item.lacks_pictures,
            discussion: item.discussion,
            points: item.points,
            origin: origin.clone(),
        });
        for saved in s.save_items(items.collect(), Some(&response.final_url))? {
            match saved {
                Saved::Created(_) => counts.created += 1,
                Saved::Updated(_) => counts.updated += 1,
                Saved::Unchanged(_) => counts.unchanged += 1,
                // The next fetch has to bring it again.
                Saved::LeftOut => can_skip = false,
            }
        }
        let own = |value: &Option<String>| value.clone().filter(|_| can_skip);
        let state = FetchState {
            etag: own(&response.etag),
            last_modified: own(&response.last_modified),
            moved_to: origin.clone().filter(|site| !same_site(link, site)),
            interval: started.interval,
            ..FetchState::default()
        };
        // Last, so that a failure above does not hide the items behind a 304.
        s.finish_fetch(feed, started, scheduled(state, None, response.retry_after))?;
        Ok(counts)
    })
}

/// The state after a fetch that worked or failed: how often it failed in a row, why, and when to
/// try again.
fn scheduled(state: FetchState, error: Option<FeedError>, asked: Option<Duration>) -> FetchState {
    let failures = error.map_or(0, |_| state.failures.saturating_add(1));
    FetchState {
        last_error: error,
        next_at: Some(next_fetch(failures, asked)),
        paused_until: asked.map(after),
        failures,
        ..state
    }
}

/// 30 minutes from now, doubled for each failure after the first. A server can ask for more.
fn next_fetch(failures: u32, asked: Option<Duration>) -> Timestamp {
    let doublings = failures.saturating_sub(1).min(10);
    after((INTERVAL * 2_u32.pow(doublings)).max(asked.unwrap_or_default()))
}

fn after(wait: Duration) -> Timestamp {
    Timestamp::now() + wait.min(MAX_WAIT)
}
