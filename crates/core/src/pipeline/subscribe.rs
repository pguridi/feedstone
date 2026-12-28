//! Finding the feed behind a link.

use std::sync::Arc;

use jiff::Timestamp;
use tokio::sync::Mutex;
use tokio::task::spawn_blocking;
use url::Url;
use uuid::Uuid;

use super::landing::check_service;
use super::refresh::{Asks, is_paused, save_feed};
use super::{Asker, Pace, PipelineError, Turn, blocking, fetcher_for, successful};
use crate::fetch::{FetchError, Fetcher, Response};
use crate::sources::discover::{Found, find_feeds};
use crate::sources::{FeedSource, ParsedFeed, Resolution, Source, Sources, is_closed_page};
use crate::store::{FetchState, Replaced, Store, StoreError};

/// How many of the feeds that a page names are tried.
pub(super) const MAX_CANDIDATES: usize = 5;
/// The largest page that is searched for feeds, in bytes. A feed may be larger.
const MAX_PAGE: usize = 10_000_000;

/// Subscribes to a feed, or to the first feed that a page names, and saves its items. For a program
/// that does this once: an app has a `Refresher`, whose requests wait for each other.
pub async fn subscribe(link: &Url, f: &Fetcher, s: &Store) -> Result<Uuid, PipelineError> {
    let (sources, pace) = (Arc::new(Sources::built_in()), Pace::new());
    let asker = Asker::new(f, &sources, &pace, s);
    Subscriber::new(asker, None, None).subscribe(link).await
}

/// The host and port on a private network that the user confirmed for a link, and what reaches it.
struct Permission {
    place: (String, u16),
    fetcher: Fetcher,
}

pub(super) struct Subscriber<'a> {
    asker: Asker<'a>,
    permission: Option<Permission>,
    /// What a refresh holds. Without it, a feed that is there already is asked in any case.
    turns: Option<&'a Mutex<Asks>>,
}

/// Why an address gave no feed, and what it gave instead.
pub(super) type NoFeed = (PipelineError, Option<Arc<Response>>);

impl<'a> Subscriber<'a> {
    pub(super) fn new(
        asker: Asker<'a>,
        allowed: Option<(String, u16)>,
        turns: Option<&'a Mutex<Asks>>,
    ) -> Self {
        let permission = allowed.map(|place| Permission {
            fetcher: fetcher_for(place.clone()),
            place,
        });
        Subscriber {
            asker,
            permission,
            turns,
        }
    }

    pub(super) async fn subscribe(&self, link: &Url) -> Result<Uuid, PipelineError> {
        let resolved = self.asker.sources.resolve(link);
        let (source, resolution) = resolved.ok_or(FetchError::BadScheme)?;
        if source.id() != FeedSource.id() {
            match self.resolved(link, source, resolution).await {
                // The link only looked like one of this source. A page that must not be fetched is no
                // way out, so there the reason stays.
                Err(
                    PipelineError::Fetch(FetchError::Status(404 | 410)) | PipelineError::Source(_),
                ) if !is_closed_page(link) => {}
                result => return result,
            }
        }
        self.ordinary(link).await
    }

    async fn resolved(
        &self,
        link: &Url,
        source: &dyn Source,
        resolution: Resolution,
    ) -> Result<Uuid, PipelineError> {
        let feed = match resolution {
            Resolution::Feed(feed) => feed,
            Resolution::Ask(request) => {
                let (answer, _) = self.asker_for(&request.url).ask(source, request).await;
                source.read_answer(link, &successful(answer?)?)?
            }
        };
        self.add(&feed).await.map_err(|(error, _)| error)
    }

    /// A link to a feed, or to a page that names one.
    async fn ordinary(&self, link: &Url) -> Result<Uuid, PipelineError> {
        let (error, page) = match self.add(link).await {
            Ok(feed) => return Ok(feed),
            Err((error, Some(page))) => (error, page),
            Err((error, None)) => return Err(error),
        };
        let found = spawn_blocking(move || named_feeds(&page)).await;
        let Found { all, declared, .. } = found.unwrap_or_else(|_| Ok(Found::default()))?;
        let mut reason = None;
        for (n, link) in all.iter().take(MAX_CANDIDATES).enumerate() {
            match self.add(link).await {
                Ok(feed) => return Ok(feed),
                // The database failed, not the feed.
                Err((error @ PipelineError::Store(_), _)) => return Err(error),
                // The page says that this is its feed, so its failure is the reason. The others are
                // guesses.
                Err((error, _)) if n < declared => reason = reason.or(Some(error)),
                Err(_) => {}
            }
        }
        Err(reason.unwrap_or(error))
    }

    /// Asks for the feed at an address, and subscribes to it.
    async fn add(&self, link: &Url) -> Result<Uuid, NoFeed> {
        let failed = |error: PipelineError| (error, None);
        if is_closed_page(link) {
            return Err(failed(PipelineError::PagesNotAllowed));
        }
        let s = self.asker.store;
        let feeds = blocking(|| s.feeds()).map_err(|error| failed(error.into()))?;
        let present = feeds.into_iter().find(|feed| feed.url == *link);
        let present = present.map(|feed| feed.id);
        // A refresh may be asking for a feed that is already there, and it can take long. The link of
        // a page that leads to such a feed can still ask a second time, which does no harm.
        let held = self.turns.filter(|_| present.is_some());
        let held = held.map(Mutex::try_lock);
        if let Some(feed) = present {
            self.allow(feed, link)
                .map_err(|error| failed(error.into()))?;
            if let Some(held) = &held {
                let state = s.fetch_state(feed).map_err(|error| failed(error.into()))?;
                let is_paused = is_paused(&state, Timestamp::now());
                // To follow it again is how the user says that a stopped feed works. It is asked as a new
                // one, whatever a refresh does, and after a pause that its server asked for.
                if is_paused {
                    let fresh = |state: FetchState| {
                        state.stopped_at?;
                        Some(FetchState {
                            paused_until: state.paused_until,
                            ..FetchState::default()
                        })
                    };
                    s.change_fetch(feed, fresh)
                        .map_err(|error| failed(error.into()))?;
                }
                if is_paused || held.is_err() && state.stopped_at.is_none() {
                    return Ok(feed);
                }
            }
        }

        let (parsed, response, _turn) = self.fetch(link).await?;
        blocking(|| self.save(link, present, parsed, &response)).map_err(failed)
    }

    /// Asks for the feed at an address. As in a refresh, the turn is to be held until all is saved, unless
    /// more was asked.
    async fn fetch(
        &self,
        link: &Url,
    ) -> Result<(ParsedFeed, Arc<Response>, Option<Turn<'_>>), NoFeed> {
        let failed = |error: PipelineError| (error, None);
        let asker = self.asker_for(link);
        let source = asker.sources.of(link);
        let (answer, mut turn) = asker.ask(source, source.plan(link)).await;
        let answer = answer.and_then(successful);
        let response = Arc::new(answer.map_err(|error| failed(error.into()))?);
        match asker.read(link, &response, &mut turn).await {
            Ok(parsed) => {
                let (parsed, turn) = asker.add_more(link, parsed, turn).await;
                Ok((parsed, response, turn))
            }
            Err(error) => Err((error.into(), Some(response))),
        }
    }

    /// Follows the feed at an address in the place of a stopped one, once it has answered. Only a feed: a
    /// page there may name another one than the user saw.
    pub(super) async fn replace(&self, old: Uuid, link: &Url) -> Result<Replaced, PipelineError> {
        let (parsed, response, _turn) = self.fetch(link).await.map_err(|(error, _)| error)?;
        blocking(|| {
            let s = self.asker.store;
            let link = s.address_to_add(link, &response.final_url)?;
            let title = title_of(&parsed, &link);
            let replaced = s.replace_feed(old, &link, title, parsed.site.as_ref())?;
            // The place is taken now. If this fails, the next refresh brings the articles.
            let started = s.fetch_state(replaced.new).unwrap_or_default();
            let _ = save_feed(replaced.new, &started, parsed, &response, s);
            Ok(replaced)
        })
    }

    fn save(
        &self,
        link: &Url,
        present: Option<Uuid>,
        parsed: ParsedFeed,
        response: &Response,
    ) -> Result<Uuid, PipelineError> {
        let s = self.asker.store;
        let answered = &response.final_url;
        if let Some(feed) = present {
            s.settle_address(feed, answered)?;
        }
        // The other spelling may be a feed that is there, or was.
        let link = &s.address_to_add(link, answered)?;
        let feed = s.add_feed(link, title_of(&parsed, link), parsed.site.as_ref())?;
        let feed = s.settle_address(feed, answered)?;
        self.allow(feed, link)?;
        let started = s.fetch_state(feed)?;
        save_feed(feed, &started, parsed, response, s)?;
        Ok(feed)
    }

    /// Only for a feed on the host that the user confirmed. A page there may name one elsewhere.
    fn allow(&self, feed: Uuid, link: &Url) -> Result<(), StoreError> {
        if let Some(Permission { place, .. }) = self.permission_for(link) {
            let (host, port) = place;
            self.asker.store.allow_host(feed, host, *port)?;
        }
        Ok(())
    }

    fn permission_for(&self, link: &Url) -> Option<&Permission> {
        self.permission.as_ref().filter(|permission| {
            let (host, port) = &permission.place;
            link.host_str() == Some(host) && link.port_or_known_default() == Some(*port)
        })
    }

    fn asker_for(&self, link: &Url) -> Asker<'_> {
        let own = self.permission_for(link);
        Asker {
            fetcher: own.map_or(self.asker.fetcher, |permission| &permission.fetcher),
            ..self.asker
        }
    }
}

/// Without a title its host, and never the whole link, which may hold a token.
fn title_of<'t>(feed: &'t ParsedFeed, link: &'t Url) -> &'t str {
    match feed.title.as_str() {
        "" => link.host_str().unwrap_or_default(),
        title => title,
    }
}

/// The feeds that a page may have.
pub(super) fn named_feeds(page: &Response) -> Result<Found, PipelineError> {
    check_service(&page.final_url)?;
    if page.body.len() > MAX_PAGE {
        return Err(FetchError::TooLarge.into());
    }
    Ok(find_feeds(&page.body, &page.final_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Such as by a shortener. The request was made by then.
    #[test]
    fn a_page_that_turns_out_to_be_on_medium_names_no_feeds() {
        let answered = |url: &str| {
            let body = "<link rel=alternate type=application/rss+xml href=/rss>";
            let answer = Response {
                final_url: url.parse().unwrap(),
                status: 200,
                content_type: None,
                body: body.into(),
                etag: None,
                last_modified: None,
                retry_after: None,
            };
            named_feeds(&answer)
        };
        for url in ["https://medium.com/@name/one", "https://name.substack.com/"] {
            let found = answered(url);
            assert!(
                matches!(found, Err(PipelineError::PagesNotAllowed)),
                "{url}: {found:?}"
            );
        }
        assert_eq!(answered("https://news.example/one").unwrap().declared, 1);
    }
}
