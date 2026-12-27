//! The whole path: subscribe to a feed, refresh it and load full articles.
//!
//! These calls may run at the same time. The store is used only between requests, never while
//! waiting for the network, and slow parsing happens on other threads. Store calls are short but
//! block, so an app should use a runtime with several threads.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::task::spawn_blocking;
use url::Url;
use uuid::Uuid;

use crate::blocks::plain_text;
use crate::extract::choose::{Extracted, Mode, extract};
use crate::extract::metadata::{Metadata, page_metadata, same_site};
use crate::extract::tags::{PublisherTag, clean_tags, page_tags};
use crate::extract::{ExtractError, parse_page};
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::{FeedSource, ParsedFeed, Source, SourceError, discover};
use crate::store::{
    Article, ContentSource, FeedError, FetchState, NewItem, Saved, Store, StoreError,
};

const MAX_PAGE_BYTES: usize = 5_000_000;
/// How many of the feeds that a page names are tried.
const MAX_CANDIDATES: usize = 5;
/// Between two fetches of a feed that works, and after its first failure.
const INTERVAL: Duration = Duration::from_secs(30 * 60);
/// The longest wait, whatever the server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// Why a call failed. The messages are for developers and never contain a link.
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
            PipelineError::Extract(_) | PipelineError::NoLink | PipelineError::OtherSite => {
                FeedError::Unknown
            }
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

    let candidates = spawn_blocking(move || discover(&response.body, &response.final_url)).await;
    for link in candidates.unwrap_or_default().iter().take(MAX_CANDIDATES) {
        // Some candidates are guesses, so a failure only means trying the next one.
        let Ok(response) = f.get(feed_request(link)?).await else {
            continue;
        };
        if let Ok((parsed, response)) = read_feed(response).await {
            return add_feed(link, parsed, &response, s);
        }
    }
    Err(error.into())
}

/// Fetches a feed now and saves what changed. The caller decides when: see `FetchState::next_at`.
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
            s.set_fetch_state(feed, &scheduled(state, None, asked))?;
            return Ok(Refresh::default());
        }
        Ok(response) => match read_feed(response).await {
            Ok((parsed, response)) => save_feed(feed, &link, parsed, &response, s),
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    if let Err(error) = &refreshed {
        s.set_fetch_state(feed, &scheduled(state, Some(error.into()), asked))?;
    }
    refreshed
}

/// Loads the page of an article, unless the article already holds it. After an error the article
/// is as it was.
pub async fn load_full(article: Uuid, f: &Fetcher, s: &Store) -> Result<(), PipelineError> {
    // Without the content, which would stay in memory during the download.
    let Article {
        feed_id,
        link,
        content_source,
        page_outdated,
        feed_version,
        ..
    } = s.article(article)?.ok_or(StoreError::NotFound)?;
    if content_source == ContentSource::Page && !page_outdated {
        return Ok(());
    }
    let link = link.ok_or(PipelineError::NoLink)?;
    let feed = s.feed(feed_id)?.ok_or(StoreError::NotFound)?.url;
    let request = Request {
        url: link.clone(),
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
    };
    let response = successful(f.get(request).await?)?;
    // A site that sends its own readers elsewhere has lost the page. A link to a third site may
    // pass through a shortener or a feed service, so there the last address is the right one.
    if same_site(&link, &feed) && !same_site(&link, &response.final_url) {
        return Err(PipelineError::OtherSite);
    }
    let page = spawn_blocking(move || read_page(&response)).await;
    // A parser that panics on a page found no article in it.
    let (metadata, tags, found) = page.unwrap_or(Err(ExtractError::NoArticle))?;
    s.save_page(
        article,
        feed_version,
        metadata,
        tags,
        found.blocks,
        found.text,
    )?;
    Ok(())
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
    let parsed = spawn_blocking(move || FeedSource.parse(&response)).await;
    // A parser that panics met a broken feed, which must wait like any other.
    parsed.unwrap_or(Err(SourceError::Malformed))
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
    save_feed(feed, link, parsed, response, s)?;
    Ok(feed)
}

/// Saves the items, and then when to fetch again. `link` is the feed's own, before redirects.
fn save_feed(
    feed: Uuid,
    link: &Url,
    parsed: ParsedFeed,
    response: &Response,
    s: &Store,
) -> Result<Refresh, PipelineError> {
    let mut counts = Refresh::default();
    for item in parsed.items {
        let saved = s.save_item(NewItem {
            feed_id: feed,
            item_key: item.key,
            link: item.link,
            metadata: item.metadata,
            tags: clean_tags(item.raw_tags),
            text: plain_text(&item.blocks),
            blocks: item.blocks,
            is_excerpt: item.is_excerpt,
        })?;
        match saved {
            Saved::Created(_) => counts.created += 1,
            Saved::Updated(_) => counts.updated += 1,
            Saved::Unchanged(_) => counts.unchanged += 1,
        }
    }
    // They describe the copy of the site that answered, and only the feed's own gets them back.
    let is_own = response.final_url.origin() == link.origin();
    let own = |value: &Option<String>| value.clone().filter(|_| is_own);
    let state = FetchState {
        etag: own(&response.etag),
        last_modified: own(&response.last_modified),
        ..FetchState::default()
    };
    // Last, so that a failure above does not hide the items behind a 304.
    s.set_fetch_state(feed, &scheduled(state, None, response.retry_after))?;
    Ok(counts)
}

/// The state after a fetch that worked or failed: how often it failed in a row, why, and when to
/// try again.
fn scheduled(state: FetchState, error: Option<FeedError>, asked: Option<Duration>) -> FetchState {
    let failures = error.map_or(0, |_| state.failures.saturating_add(1));
    FetchState {
        last_error: error,
        next_at: Some(next_fetch(failures, asked)),
        failures,
        ..state
    }
}

/// 30 minutes from now, doubled for each failure after the first. A server can ask for more.
fn next_fetch(failures: u32, asked: Option<Duration>) -> Timestamp {
    let doublings = failures.saturating_sub(1).min(10);
    let wait = (INTERVAL * 2_u32.pow(doublings)).max(asked.unwrap_or_default());
    Timestamp::now() + wait.min(MAX_WAIT)
}
