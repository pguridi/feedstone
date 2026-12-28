//! The whole path: subscribe to a feed, refresh it and load full articles.
//!
//! These calls may run at the same time. The store is used only between requests, never while
//! waiting for the network, and slow parsing happens on other threads. Saving blocks its thread, so
//! an app should use a runtime with several threads: other tasks then move to another one.

mod landing;

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::task::{block_in_place, spawn_blocking};
use url::Url;
use uuid::Uuid;

use crate::blocks::plain_text;
use crate::extract::choose::{Extracted, Mode, extract};
use crate::extract::metadata::{Metadata, page_metadata, same_site, web_link};
use crate::extract::tags::{PublisherTag, clean_tags, page_tags};
use crate::extract::{ExtractError, parse_page};
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::discover::find_feeds;
use crate::sources::{FeedSource, ParsedFeed, Source, SourceError};
use crate::store::{
    Article, ContentSource, FeedError, FetchState, NewItem, Saved, Store, StoreError,
};

use landing::{check_address, is_other_page};

const MAX_PAGE_BYTES: usize = 5_000_000;
/// How many of the feeds that a page names are tried.
const MAX_CANDIDATES: usize = 5;
/// Between two fetches of a feed that works, and after its first failure.
const INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Before trying again when no feed could be reached.
const OFFLINE_WAIT: Duration = Duration::from_secs(5 * 60);
/// The longest wait, whatever the server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    /// Includes answers with a status that is not a success.
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Extract(#[from] ExtractError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the article has no link")]
    NoLink,
    #[error("the page redirects to another site")]
    OtherSite,
    #[error("the page redirects to the site's home page")]
    HomePage,
    #[error("the page redirects to something else on its site")]
    OtherPage,
    #[error("the link leads to a file, not to a web page")]
    NotAPage,
}

impl From<&PipelineError> for FeedError {
    fn from(error: &PipelineError) -> FeedError {
        match error {
            PipelineError::Fetch(error) => match error {
                FetchError::BlockedAddress => FeedError::BlockedAddress,
                FetchError::BadScheme => FeedError::InvalidLink,
                FetchError::TooLarge => FeedError::TooLarge,
                FetchError::Timeout => FeedError::Timeout,
                FetchError::Network => FeedError::Network,
                FetchError::Status(404 | 410) => FeedError::NotFound,
                FetchError::Status(400..=499) => FeedError::Refused,
                FetchError::Status(_) | FetchError::TooManyRedirects => FeedError::Server,
            },
            PipelineError::Source(_) => FeedError::NotAFeed,
            PipelineError::Store(_) => FeedError::Storage,
            // Only for the page of an article.
            PipelineError::Extract(_)
            | PipelineError::NoLink
            | PipelineError::OtherSite
            | PipelineError::HomePage
            | PipelineError::OtherPage
            | PipelineError::NotAPage => FeedError::Unknown,
        }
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

/// Subscribes to a feed, or to the first feed that a page names, and saves its items.
pub async fn subscribe(link: &Url, f: &Fetcher, s: &Store) -> Result<Uuid, PipelineError> {
    let response = Arc::new(successful(f.get(feed_request(link)?).await?)?);
    let error = match parse_feed(&response).await {
        Ok(parsed) => return add_feed(link, parsed, &response, s),
        Err(error) => error,
    };

    let found = spawn_blocking(move || find_feeds(&response.body, &response.final_url)).await;
    let (candidates, declared) = found.unwrap_or_default();
    let mut reason = None;
    for (n, link) in candidates.iter().take(MAX_CANDIDATES).enumerate() {
        let fetched = match f.get(feed_request(link)?).await {
            Ok(response) => read_feed(response).await,
            Err(error) => Err(error.into()),
        };
        match fetched {
            Ok((parsed, response)) => return add_feed(link, parsed, &response, s),
            // The page says that this is its feed, so its failure is the reason. The others are
            // guesses.
            Err(error) if n < declared => reason = reason.or(Some(error)),
            Err(_) => {}
        }
    }
    Err(reason.unwrap_or(error.into()))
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

/// Loads the page of an article, unless the article already holds it. After an error the article
/// is as it was.
///
/// The feed can change the entry in the meantime. Then the article has
/// `page_outdated`, and the page has to be loaded again.
pub async fn load_full(article: Uuid, f: &Fetcher, s: &Store) -> Result<(), PipelineError> {
    // Without the content, which would stay in memory during the download.
    let Article {
        feed_id,
        link,
        content_source,
        page_outdated,
        feed_version,
        metadata: entry,
        ..
    } = s.article(article)?.ok_or(StoreError::NotFound)?;
    if content_source == ContentSource::Page && !page_outdated {
        return Ok(());
    }
    let link = link.ok_or(PipelineError::NoLink)?;
    let feed = s.feed(feed_id)?.ok_or(StoreError::NotFound)?;
    let moved_to = s.fetch_state(feed_id)?.moved_to;
    let request = Request {
        url: link.clone(),
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
    };
    let response = successful(f.get(request).await?)?;
    let url = response.final_url.clone();
    // The feed's own site has two addresses after it moved.
    let is_own = |link: &Url| {
        same_site(link, &feed.url) || moved_to.as_ref().is_some_and(|site| same_site(link, site))
    };
    let redirected = check_address(&link, &url, is_own)?;
    if !response.is_html() {
        return Err(PipelineError::NotAPage);
    }
    // A parser that panics on a page found no article in it.
    let page = off_thread(move || read_page(&response), ExtractError::NoArticle);
    let (metadata, tags, found) = page.await?;
    if redirected && is_other_page(&link, &entry, &feed.title, &url, &metadata) {
        return Err(PipelineError::OtherPage);
    }
    blocking(|| {
        s.save_page(
            article,
            feed_version,
            metadata,
            tags,
            found.blocks,
            found.text,
        )
    })?;
    Ok(())
}

/// Parses on another thread. `crashed` is the error when the parser panics.
async fn off_thread<T: Send + 'static, E: Send + 'static>(
    parse: impl FnOnce() -> Result<T, E> + Send + 'static,
    crashed: E,
) -> Result<T, E> {
    spawn_blocking(parse).await.unwrap_or(Err(crashed))
}

/// Runs work that blocks, after moving the other tasks of this thread to another one. A runtime
/// with one thread has no other, so there they wait.
fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match Handle::current().runtime_flavor() {
        RuntimeFlavor::MultiThread => block_in_place(work),
        _ => work(),
    }
}

fn feed_request(link: &Url) -> Result<Request, SourceError> {
    let request = FeedSource.plan(link).into_iter().next();
    request.ok_or(SourceError::NotAFeed)
}

fn successful(response: Response) -> Result<Response, FetchError> {
    match response.status {
        200..=299 => Ok(response),
        status => Err(FetchError::Status(status)),
    }
}

async fn read_feed(response: Response) -> Result<(ParsedFeed, Arc<Response>), PipelineError> {
    let response = Arc::new(successful(response)?);
    Ok((parse_feed(&response).await?, response))
}

/// Parses on another thread. The response is shared because it can be large.
async fn parse_feed(response: &Arc<Response>) -> Result<ParsedFeed, SourceError> {
    let response = Arc::clone(response);
    // A parser that panics met a broken feed, which must wait like any other.
    off_thread(move || FeedSource.parse(&response), SourceError::Malformed).await
}

fn read_page(page: &Response) -> Result<(Metadata, Vec<PublisherTag>, Extracted), ExtractError> {
    let url = &page.final_url;
    let found = extract(&page.body, url, Mode::Both)?;
    let doc = parse_page(&page.body)?;
    Ok((
        page_metadata(&doc, url, &found.text),
        page_tags(&doc, url),
        found,
    ))
}

fn add_feed(
    link: &Url,
    parsed: ParsedFeed,
    response: &Response,
    s: &Store,
) -> Result<Uuid, PipelineError> {
    // Never the whole link, which may hold a token.
    let title = match parsed.title.as_str() {
        "" => link.host_str().unwrap_or_default(),
        title => title,
    };
    let feed = s.add_feed(link, title, parsed.site.as_ref())?;
    let started = s.fetch_state(feed)?;
    save_feed(feed, link, &started, parsed, response, s)?;
    Ok(feed)
}

/// Saves the items, and then when to fetch again. `link` is the feed's own, before redirects, and
/// `started` the state that the fetch started from.
fn save_feed(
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

#[cfg(test)]
mod tests {
    use super::off_thread;

    #[tokio::test]
    async fn a_parser_that_panics_gives_an_error() {
        let parse = || -> Result<(), &str> { panic!("on purpose") };
        assert_eq!(off_thread(parse, "crashed").await, Err("crashed"));
    }
}
