//! The whole path: subscribe to a feed, refresh it and load full articles.
//!
//! These calls may run at the same time. The store is used only between requests, never while
//! waiting for the network, and slow parsing happens on other threads. Saving blocks its thread, so
//! an app should use a runtime with several threads: other tasks then move to another one.

mod landing;
mod look;
mod pace;
mod page;
mod refresh;
mod replace;
mod stopped;
mod subscribe;

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::task::{block_in_place, spawn_blocking};
use url::Url;

use crate::extract::ExtractError;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::podcasts::{FoundPodcast, read_results};
use crate::sources::{ApplePodcasts, ParsedFeed, Source, SourceError, Sources};
use crate::store::{FeedError, FetchState, MONTH, Store, StoreError};
use refresh::Errand;

pub use look::{Look, LookEntry};
pub(crate) use pace::Host;
pub use pace::{Pace, Turn};
pub use page::{load_full, needs_page};
pub use refresh::{
    Refresh, Refresher, Which, forgive_failure, is_due, is_paused, refresh, was_reached,
};
pub use replace::may_ask_site;
pub use stopped::{Sign, sign_of};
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
    /// A feed that stopped answers again, but with nothing that is known from before.
    #[error("the address has another feed now")]
    OtherFeed,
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
                FetchError::Status(404) => FeedError::NotFound,
                FetchError::Status(410) => FeedError::Gone,
                FetchError::Status(400..=499) => FeedError::Refused,
                FetchError::Status(_) | FetchError::TooManyRedirects => FeedError::Server,
            },
            PipelineError::Source(_) => FeedError::NotAFeed,
            PipelineError::Store(_) => FeedError::Storage,
            PipelineError::OtherFeed => FeedError::OtherFeed,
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
pub(crate) fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match Handle::current().runtime_flavor() {
        RuntimeFlavor::MultiThread => block_in_place(work),
        _ => work(),
    }
}

/// The longest wait, whatever a server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// The same for the next try of a stopped feed: a month, and a day more.
const MAX_WAIT_STOPPED: Duration = MONTH.unsigned_abs().saturating_add(MAX_WAIT);

/// The longest wait for the next try of a feed.
fn longest_wait(state: &FetchState) -> Duration {
    match state.stopped_at {
        Some(_) => MAX_WAIT_STOPPED,
        None => MAX_WAIT,
    }
}

fn after(wait: Duration, limit: Duration) -> Timestamp {
    Timestamp::now() + wait.min(limit)
}

/// No wait is longer than `limit`, so a later time was set while the clock was wrong.
fn has_come(time: Option<Timestamp>, now: Timestamp, limit: Duration) -> bool {
    time.is_none_or(|time| time <= now || time > now + limit)
}

/// For how long the server wants no more requests, because it has too much to do.
fn wanted_pause<B>(answer: &Response<B>) -> Option<Duration> {
    answer
        .retry_after
        .filter(|_| matches!(answer.status, 429 | 503))
}

fn successful(response: Response) -> Result<Response, FetchError> {
    match response.status {
        200..=299 => Ok(response),
        status => Err(FetchError::Status(status)),
    }
}

/// Asks for podcasts by name. `request` is from [`crate::sources::podcasts::search_request`].
pub async fn find_podcasts(
    request: Request,
    fetcher: &Fetcher,
    pace: &Pace,
) -> Result<Vec<FoundPodcast>, PipelineError> {
    let mut turn = pace.turn(&request.url, Some(&ApplePodcasts)).await;
    let answer = successful(turn.ask(fetcher, request).await?)?;
    Ok(read_results(&answer)?)
}

/// What it takes to ask for a feed and read the answer.
#[derive(Clone, Copy)]
struct Asker<'a> {
    fetcher: &'a Fetcher,
    /// Shared, because answers are read on other threads.
    sources: &'a Arc<Sources>,
    pace: &'a Pace,
    store: &'a Store,
    /// Whether this is part of a refresh, which has few places.
    in_refresh: bool,
    /// When the user asked for this, or `None` when a pause that a host wants holds in any case, as for
    /// what the app does by itself: see `Pace::is_paused`.
    clicked: Option<Instant>,
    /// Why it asks.
    errand: Errand,
}

/// What reaches this host and port on a private network. Only the feed that the user allowed it for
/// may use it.
fn fetcher_for(place: (String, u16)) -> Fetcher {
    Fetcher::new(HashSet::from([place]))
}

impl<'a> Asker<'a> {
    /// Outside a refresh, for the user.
    fn new(
        fetcher: &'a Fetcher,
        sources: &'a Arc<Sources>,
        pace: &'a Pace,
        store: &'a Store,
    ) -> Self {
        Asker {
            fetcher,
            sources,
            pace,
            store,
            in_refresh: false,
            clicked: Some(Instant::now()),
            errand: Errand::Turn,
        }
    }

    /// Waits for the turn of a source and asks. The turn that is given back holds only the place in
    /// the refresh, for as long as the answer is read.
    async fn ask(
        &self,
        source: &dyn Source,
        request: Request,
    ) -> (Result<Response, FetchError>, Turn<'a>) {
        let turn = self.turn(source, &request.url).await;
        self.ask_in(turn, request).await
    }

    async fn turn(&self, source: &dyn Source, url: &Url) -> Turn<'a> {
        match self.in_refresh {
            true => self.pace.turn_in_refresh(url, source).await,
            false => self.pace.turn(url, Some(source)).await,
        }
    }

    async fn ask_in(
        &self,
        mut turn: Turn<'a>,
        request: Request,
    ) -> (Result<Response, FetchError>, Turn<'a>) {
        let answer = turn.ask(self.fetcher, request).await;
        (answer, turn)
    }

    /// Asks in this turn, or `None` when the host wants a pause. It may have said so while this waited
    /// for the turn.
    async fn ask_unless_paused(
        &self,
        turn: Turn<'a>,
        request: Request,
    ) -> Option<(Result<Response, FetchError>, Turn<'a>)> {
        if self.pace.is_paused(&request.url, self.clicked) {
            return None;
        }
        Some(self.ask_in(turn, request).await)
    }

    /// Reads a feed on another thread, in the turn in which it was asked. The response is shared
    /// because it can be large.
    async fn read(
        &self,
        feed: &Url,
        response: &Arc<Response>,
        turn: &mut Turn<'_>,
    ) -> Result<ParsedFeed, SourceError> {
        turn.wait_to_read(response).await;
        let (sources, feed) = (Arc::clone(self.sources), feed.clone());
        let response = Arc::clone(response);
        // A parser that panics met a broken feed, which must wait like any other.
        let parse = move || sources.of(&feed).parse(&response);
        off_thread(parse, SourceError::Malformed).await
    }

    /// Asks for what else the source of a feed needs. Without an answer the feed stays as it is.
    /// Takes the turn of the feed, because this waits for turns of its own, and gives it back when it
    /// was not needed.
    async fn add_more<'t>(
        &self,
        feed: &Url,
        mut parsed: ParsedFeed,
        turn: Turn<'t>,
    ) -> (ParsedFeed, Option<Turn<'t>>) {
        let source = self.sources.of(feed);
        // It reads what the feed says, so it can panic like a parser. Then there is no more to ask.
        let more = AssertUnwindSafe(|| source.more(&parsed));
        let requests = blocking(|| catch_unwind(more)).unwrap_or_default();
        let Some(request) = requests.into_iter().next() else {
            return (parsed, Some(turn));
        };
        drop(turn);
        let turn = self.turn(source, &request.url).await;
        let answer = self.ask_unless_paused(turn, request).await;
        let answers: Vec<_> = answer
            .and_then(|(answer, _)| answer.ok())
            .into_iter()
            .collect();
        // Whatever was added before a panic is as good as what comes without one.
        let add = AssertUnwindSafe(|| source.parse_more(&mut parsed, &answers));
        let _ = blocking(|| catch_unwind(add));
        (parsed, None)
    }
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

#[cfg(test)]
mod test {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    use uuid::Uuid;

    use super::*;

    /// One that reaches only these private hosts, with the folder of its database, which the test removes.
    pub(super) fn refresher(allowed: HashSet<(String, u16)>) -> (Refresher, PathBuf) {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&folder).unwrap();
        let refresher = Refresher::new(
            Arc::new(Store::open(&folder.join("test.db")).unwrap()),
            Arc::new(Fetcher::new(allowed)),
            Arc::new(Sources::built_in()),
            Arc::default(),
        );
        (refresher, folder)
    }
}
