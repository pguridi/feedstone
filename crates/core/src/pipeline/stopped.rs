//! When a feed stops, and how it comes back.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use super::refresh::{Errand, is_paused};
use super::{Asker, PipelineError, Refresher};
use crate::fetch::FetchError;
use crate::sources::SourceError;
pub use crate::store::Sign;
use crate::store::{FeedError, FetchState, MONTH, StoreError};

const DAY: SignedDuration = SignedDuration::from_hours(24);
/// For how long a stopped feed is asked each day: see `next_try`. Less than three days, because each try is
/// a little later than a day after the last.
const TRIES: SignedDuration = SignedDuration::from_hours(3 * 24 - 1);

/// What a failure says about a feed. `None` when the error does not say that it is dead: a server that has
/// too much to do is alive, and an address is often blocked by the network of the user.
pub fn sign_of(error: &PipelineError) -> Option<Sign> {
    match error {
        PipelineError::Fetch(error) => match error {
            FetchError::Status(410) => Some(Sign::Gone),
            FetchError::Status(429) | FetchError::TooLarge | FetchError::BlockedAddress => None,
            FetchError::Status(_)
            | FetchError::Network
            | FetchError::Timeout
            | FetchError::TooManyRedirects
            | FetchError::BadScheme => Some(Sign::Failed),
        },
        PipelineError::Source(_) => Some(Sign::Failed),
        PipelineError::Store(_) | PipelineError::OtherFeed => None,
        // Only for the page of an article.
        PipelineError::Extract(_)
        | PipelineError::NoLink
        | PipelineError::OtherSite
        | PipelineError::HomePage
        | PipelineError::OtherPage
        | PipelineError::NotAPage
        | PipelineError::PagesNotAllowed => None,
    }
}

/// Whether a failure may be only of this moment.
pub(super) fn may_work_later(error: &PipelineError) -> bool {
    matches!(
        error,
        PipelineError::Fetch(
            FetchError::Status(429 | 500..=599) | FetchError::Network | FetchError::Timeout
        )
    )
}

/// The same for one that may be only of the network of the user, so that it says little about the feed: a
/// login page, or an ad blocker.
fn says_little(error: &PipelineError) -> bool {
    may_work_later(error)
        || matches!(
            error,
            PipelineError::Fetch(FetchError::BlockedAddress)
                | PipelineError::Source(SourceError::NotAFeed)
        )
}

/// When a stopped feed is asked again after a failure: in a month, or the next day when the answer says
/// little about the feed. That is on three days at most, and then it waits for its month again. Meanwhile
/// `Failing::counted_at`, which no day needs any more, has the first of these tries.
pub(super) fn next_try(state: &mut FetchState, error: &PipelineError, now: Timestamp) -> Duration {
    if says_little(error) {
        let first = state.failing.last_counted(now);
        let first = first.filter(|first| now.duration_since(*first) < MONTH / 2);
        let first = first.unwrap_or(now);
        state.failing.counted_at = Some(first);
        if now.duration_since(first) < TRIES {
            return DAY.unsigned_abs();
        }
    }
    MONTH.unsigned_abs()
}

/// Takes back the start of the daily tries, if it was the failure that is taken back now. They are a day
/// apart, so an earlier start is from another one.
pub(super) fn forget_try(state: &mut FetchState, now: Timestamp) {
    let first = state.failing.last_counted(now);
    if state.stopped_at.is_some() && first.is_some_and(|first| now.duration_since(first) < DAY) {
        state.failing.counted_at = None;
    }
}

/// Why a feed is shown to fail. Whether a stopped one is another feed by now stays the question, until an
/// answer says more.
pub(super) fn reason(state: &FetchState, error: &PipelineError) -> FeedError {
    let is_asked = state.stopped_at.is_some() && state.last_error == Some(FeedError::OtherFeed);
    match is_asked && says_little(error) {
        true => FeedError::OtherFeed,
        false => error.into(),
    }
}

impl Refresher {
    /// Asks one stopped feed now. `accept` also takes one that seems to be another feed. One that came
    /// back meanwhile is not asked.
    pub async fn retry(&self, feed: Uuid, accept: bool) -> Result<(), PipelineError> {
        if !self.store.follows(feed)? {
            return Err(StoreError::NotFound.into());
        }
        let state = self.store.fetch_state(feed)?;
        if state.stopped_at.is_none() {
            return Ok(());
        }
        let busy = || FetchError::Status(429);
        if is_paused(&state, Timestamp::now()) {
            return Err(busy().into());
        }
        let link = self.store.feed(feed)?.ok_or(StoreError::NotFound)?.url;
        let asker = Asker {
            // For its host this is no click, or trying many feeds would ask a host that wants a pause for
            // each of them.
            clicked: None,
            errand: Errand::Retry { accept },
            ..Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store)
        };
        let turn = asker.turn(self.sources.of(&link), &link).await;
        // Its host may have asked for a pause while this waited.
        asker.refresh(feed, turn).await?.ok_or_else(busy)?;
        Ok(())
    }
}
