//! Fetching a feed again, and when.

use std::time::Duration;

use jiff::Timestamp;
use url::Url;
use uuid::Uuid;

use super::{PipelineError, blocking, feed_request, read_feed};
use crate::blocks::plain_text;
use crate::extract::metadata::{same_site, web_link};
use crate::extract::tags::clean_tags;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::ParsedFeed;
use crate::store::{FeedError, FetchState, NewItem, Saved, Store, StoreError};

/// Between two fetches of a feed that works, and after its first failure.
const INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Before trying again when no feed could be reached.
const OFFLINE_WAIT: Duration = Duration::from_secs(5 * 60);
/// The longest wait, whatever the server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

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
    let answer = match feed_request(&link) {
        Ok(request) => {
            let request = Request {
                etag: state.etag.clone(),
                last_modified: state.last_modified.clone(),
                ..request
            };
            f.get(request).await.map_err(PipelineError::from)
        }
        Err(error) => Err(error.into()),
    };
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
    blocking(|| {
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
        });
        for saved in s.save_items(items.collect())? {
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
            // Only the site, because the rest of the address may be private.
            moved_to: web_link(&response.final_url, "/").filter(|site| !same_site(link, site)),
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
