//! When a feed stops, and how it comes back.

use jiff::Timestamp;
use uuid::Uuid;

use super::refresh::is_paused;
use super::{Asker, PipelineError, Refresher};
use crate::fetch::FetchError;
pub use crate::store::Sign;
use crate::store::StoreError;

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
            retry: Some(accept),
            ..Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store)
        };
        let turn = asker.turn(self.sources.of(&link), &link).await;
        // Its host may have asked for a pause while this waited.
        asker.refresh(feed, turn).await?.ok_or_else(busy)?;
        Ok(())
    }
}
