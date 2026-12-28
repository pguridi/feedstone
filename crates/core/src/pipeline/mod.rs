//! The whole path: subscribe to a feed, refresh it and load full articles.
//!
//! These calls may run at the same time. The store is used only between requests, never while
//! waiting for the network, and slow parsing happens on other threads. Saving blocks its thread, so
//! an app should use a runtime with several threads: other tasks then move to another one.

mod landing;
mod pace;
mod page;
mod refresh;
mod subscribe;

use std::sync::Arc;

use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::task::{block_in_place, spawn_blocking};
use url::Url;

use crate::extract::ExtractError;
use crate::fetch::{FetchError, Request, Response};
use crate::sources::{FeedSource, ParsedFeed, Source, SourceError};
use crate::store::{FeedError, StoreError};

pub use pace::{Pace, Turn};
pub use page::{load_full, needs_page};
pub use refresh::{
    Refresh, Refresher, Which, forgive_failure, is_due, is_paused, refresh, was_reached,
};
pub use subscribe::subscribe;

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
    #[error("the pages of this feed must not be fetched")]
    PagesNotAllowed,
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
            // The next ones are only for the page of an article.
            PipelineError::PagesNotAllowed => FeedError::Refused,
            PipelineError::Extract(_)
            | PipelineError::NoLink
            | PipelineError::OtherSite
            | PipelineError::HomePage
            | PipelineError::OtherPage
            | PipelineError::NotAPage => FeedError::Unknown,
        }
    }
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

fn feed_request(link: &Url) -> Request {
    FeedSource.plan(link)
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

#[cfg(test)]
mod tests {
    use super::off_thread;

    #[tokio::test]
    async fn a_parser_that_panics_gives_an_error() {
        let parse = || -> Result<(), &str> { panic!("on purpose") };
        assert_eq!(off_thread(parse, "crashed").await, Err("crashed"));
    }
}
