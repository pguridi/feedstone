//! Another feed for one that stopped.

use tokio::task::spawn_blocking;
use url::Url;
use uuid::Uuid;

use super::subscribe::{MAX_CANDIDATES, Subscriber, named_feeds};
use super::{Asker, Look, PipelineError, Refresher, blocking};
use crate::fetch::FetchError;
use crate::sources::discover::Found;
use crate::sources::is_closed_page;
use crate::store::{Replaced, StoreError, is_spelling_of};

/// Whether `Refresher::find_on_site` may ask this site.
pub fn may_ask_site(site: &Url) -> bool {
    crate::fetch::is_web(site) && !is_closed_page(site)
}

impl Refresher {
    /// The first feed that the site of a stopped one names and that works. Nothing is saved, and only
    /// public addresses are asked. `None` when it names no other feed. An error when it named one that
    /// may work later.
    pub async fn find_on_site(&self, dead: Uuid) -> Result<Option<Look>, PipelineError> {
        let feeds = blocking(|| self.store.feed_infos())?;
        let mut stopped = feeds.into_iter().filter(|feed| feed.stopped.is_some());
        let dead = stopped.find(|feed| feed.feed.id == dead);
        let dead = dead.ok_or(StoreError::NotFound)?;
        let site = dead.site.ok_or(StoreError::NotFound)?;
        let can_replace = |link: &Url| {
            let is_less_safe = dead.feed.url.scheme() == "https" && link.scheme() != "https";
            !is_less_safe && !is_spelling_of(link, &dead.feed.url)
        };
        let page = match self.look_at(&site).await {
            Ok(look) => return Ok(can_replace(&look.url).then_some(look)),
            Err((_, Some(page))) => page,
            Err((error, None)) => return Err(error),
        };
        let found = spawn_blocking(move || named_feeds(&page)).await;
        let Found { mut all, named, .. } = found.unwrap_or_else(|_| Ok(Found::default()))?;
        all.truncate(named);
        all.retain(can_replace);
        let mut reason = None;
        for link in all.iter().take(MAX_CANDIDATES) {
            match self.look_at(link).await {
                Ok(look) => return Ok(Some(look)),
                // The database failed, not the feed.
                Err((error @ PipelineError::Store(_), _)) => return Err(error),
                Err((error, _)) if may_work_later(&error) => reason = reason.or(Some(error)),
                Err(_) => {}
            }
        }
        reason.map_or(Ok(None), Err)
    }

    /// Follows the feed at an address in the place of a stopped one: see `Store::replace_feed`. One that is
    /// followed already is asked only when it stopped too. Any other has to answer first, and when it does
    /// not, nothing changes. As for a look, the address must be public, and a pause of its host holds.
    pub async fn replace(&self, old: Uuid, link: &Url) -> Result<Replaced, PipelineError> {
        let feeds = blocking(|| self.store.feed_infos())?;
        let there = feeds
            .into_iter()
            .find(|feed| is_spelling_of(&feed.feed.url, link));
        let link = match there {
            Some(there) if there.stopped.is_none() || there.feed.id == old => {
                let url = &there.feed.url;
                return Ok(blocking(|| self.store.replace_feed(old, url, "", None))?);
            }
            Some(there) => there.feed.url,
            None => link.clone(),
        };
        if self.pace.is_paused(&link, None) || blocking(|| self.wants_pause(&link))? {
            return Err(FetchError::Status(429).into());
        }
        let asker = Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store);
        let replaced = Subscriber::new(asker, None, None).replace(old, &link).await;
        if let Err(PipelineError::Fetch(error)) = &replaced {
            self.rest(&link, error);
        }
        replaced
    }
}

/// Whether a failure may be only of this moment.
fn may_work_later(error: &PipelineError) -> bool {
    matches!(
        error,
        PipelineError::Fetch(
            FetchError::Network | FetchError::Timeout | FetchError::Status(429 | 500..=599)
        )
    )
}
