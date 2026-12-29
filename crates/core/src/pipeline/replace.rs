//! Another feed for one that stopped.

use url::Url;
use uuid::Uuid;

use super::refresh::save_feed;
use super::stopped::may_work_later;
use super::subscribe::{MAX_CANDIDATES, feeds_on};
use super::{Asker, Look, PipelineError, Refresher, blocking};
use crate::sources::discover::Found;
use crate::sources::{SourceError, is_closed_page};
use crate::store::{Replaced, StoreError, is_spelling_of, own_title};

/// Whether `Refresher::find_on_site` may ask this site.
pub fn may_ask_site(site: &Url) -> bool {
    crate::fetch::is_web(site) && !is_closed_page(site)
}

impl Refresher {
    /// The first feed that the site of a stopped one names and that works. Nothing is saved, and only
    /// public addresses are asked. `None` when it names no other feed. When it names some, but none that can
    /// be used, the error is `NotAFeed`, or that of one that may work later.
    pub async fn find_on_site(&self, dead: Uuid) -> Result<Option<Look>, PipelineError> {
        let feeds = blocking(|| self.store.feed_infos())?;
        let mut stopped = feeds.iter().filter(|feed| feed.stopped.is_some());
        let dead = stopped.find(|feed| feed.feed.id == dead);
        let dead = dead.ok_or(StoreError::NotFound)?;
        let site = dead.site.as_ref().filter(|site| may_ask_site(site));
        let site = site.ok_or(StoreError::NotFound)?;
        let is_other = |link: &Url| !is_spelling_of(link, &dead.feed.url);
        // One that is followed, but may belong to somebody else now, is no better than the dead one.
        let waiting = feeds.iter().filter(|feed| feed.waits_for_user());
        let waiting: Vec<_> = waiting.map(|feed| &feed.feed.url).collect();
        let can_be_used = |link: &Url| {
            let is_less_safe = dead.feed.url.scheme() == "https" && link.scheme() != "https";
            !is_less_safe && !waiting.iter().any(|other| is_spelling_of(link, other))
        };
        let page = match self.look_at(site).await {
            Ok(look) if !is_other(&look.url) => return Ok(None),
            Ok(look) if can_be_used(&look.url) => return Ok(Some(look)),
            Ok(_) => return Err(SourceError::NotAFeed.into()),
            Err((_, Some(page))) => page,
            Err((error, None)) => return Err(error),
        };
        let Found { mut all, named, .. } = feeds_on(page).await?;
        all.truncate(named);
        all.retain(is_other);
        if all.is_empty() {
            return Ok(None);
        }
        let mut reason = None;
        let usable = all.iter().filter(|link| can_be_used(link));
        for link in usable.take(MAX_CANDIDATES) {
            match self.look_at(link).await {
                Ok(look) => return Ok(Some(look)),
                // The database failed, not the feed.
                Err((error @ PipelineError::Store(_), _)) => return Err(error),
                Err((error, _)) if may_work_later(&error) => reason = reason.or(Some(error)),
                Err(_) => {}
            }
        }
        Err(reason.unwrap_or(SourceError::NotAFeed.into()))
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
            // The store checks it again.
            Some(there) if there.waits_for_user() => return Err(StoreError::NotFound.into()),
            Some(there) => there.feed.url,
            None => link.clone(),
        };
        // Only a feed: a page there may name another one than the user saw.
        let asked = self.ask_once(&link).await;
        let (parsed, response, turn) = asked.map_err(|(error, _)| error)?;
        let asker = Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store);
        // As in a refresh, the turn is held until all is saved, unless more was asked.
        let (parsed, _turn) = asker.add_more(&link, parsed, turn).await;
        blocking(|| {
            let s = &self.store;
            let link = s.address_to_add(&link, &response.final_url)?;
            let title = own_title(&parsed.title, &link);
            let replaced = s.replace_feed(old, &link, &title, parsed.site.as_ref())?;
            // The place is taken now. If this fails, the next refresh brings the articles.
            let started = s.fetch_state(replaced.new).unwrap_or_default();
            let _ = save_feed(replaced.new, &started, parsed, &response, s);
            Ok(replaced)
        })
    }
}
