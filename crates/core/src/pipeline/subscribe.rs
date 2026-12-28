//! Finding the feed behind a link.

use std::sync::Arc;

use tokio::task::spawn_blocking;
use url::Url;
use uuid::Uuid;

use super::refresh::save_feed;
use super::{PipelineError, parse_feed, read_feed, successful};
use crate::fetch::{Fetcher, Response};
use crate::sources::discover::find_feeds;
use crate::sources::{FeedSource, ParsedFeed, Source};
use crate::store::Store;

/// How many of the feeds that a page names are tried.
const MAX_CANDIDATES: usize = 5;

/// Subscribes to a feed, or to the first feed that a page names, and saves its items.
pub async fn subscribe(link: &Url, f: &Fetcher, s: &Store) -> Result<Uuid, PipelineError> {
    let response = Arc::new(successful(f.get(FeedSource.plan(link)).await?)?);
    let error = match parse_feed(&response).await {
        Ok(parsed) => return add_feed(link, parsed, &response, s),
        Err(error) => error,
    };

    let found = spawn_blocking(move || find_feeds(&response.body, &response.final_url)).await;
    let (candidates, declared) = found.unwrap_or_default();
    let mut reason = None;
    for (n, link) in candidates.iter().take(MAX_CANDIDATES).enumerate() {
        let fetched = match f.get(FeedSource.plan(link)).await {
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
