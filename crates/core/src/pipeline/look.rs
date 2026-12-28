//! A look at a feed that nobody follows yet: only titles, and nothing is stored.

use std::cmp::Reverse;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use url::Url;

use super::refresh::{Refresher, is_paused};
use super::subscribe::NoFeed;
use super::{Asker, PipelineError, Turn, blocking, successful};
use crate::blocks::plain_text;
use crate::extract::metadata::{date_of, sort_date};
use crate::fetch::{FetchError, Response};
use crate::sources::{ParsedFeed, ParsedItem, is_closed_page};
use crate::store::{StoreError, is_spelling_of, start_of_descriptions, start_of_words};

/// How many entries a look has.
const MAX_ENTRIES: usize = 5;
/// How long a host is left alone that says "too many requests" without a time. A feed that is followed
/// waits longer after each failure, but a click on "Try again" would ask at once.
const REST: Duration = Duration::from_secs(5 * 60);

/// What a feed has now. All of it is outside content, as plain text.
pub struct Look {
    /// The address that was asked, which may hold a secret.
    pub url: Url,
    /// Empty when the feed has none.
    pub title: String,
    /// The newest first.
    pub entries: Vec<LookEntry>,
}

pub struct LookEntry {
    /// The title or, without one, the first words, of at most 200 characters. Empty when it has neither.
    pub title: String,
    /// Never in the future.
    pub published: Option<Timestamp>,
}

impl Refresher {
    /// Asks a feed once for its newest entries. Only at a public address, whatever the user allowed for
    /// a feed that they follow. A pause that the host wants holds here, though the user clicked: they
    /// can click on many feeds of one host.
    pub async fn look(&self, feed: &Url) -> Result<Look, PipelineError> {
        self.look_at(feed).await.map_err(|(error, _)| error)
    }

    /// The same, but whatever answered instead of a feed comes with the error.
    pub(super) async fn look_at(&self, feed: &Url) -> Result<Look, NoFeed> {
        let (parsed, _, _turn) = self.ask_once(feed).await?;
        Ok(blocking(|| {
            Look::new(feed.clone(), parsed, Timestamp::now())
        }))
    }

    /// Asks a feed as `look` says. The turn is to be held until the answer is used.
    pub(super) async fn ask_once(
        &self,
        feed: &Url,
    ) -> Result<(ParsedFeed, Arc<Response>, Turn<'_>), NoFeed> {
        let failed = |error: PipelineError| (error, None);
        if is_closed_page(feed) {
            return Err(failed(PipelineError::PagesNotAllowed));
        }
        // As for a page: nobody is asked, and the last answer still holds.
        let paused = || failed(FetchError::Status(429).into());
        if blocking(|| self.wants_pause(feed)).map_err(|error| failed(error.into()))? {
            return Err(paused());
        }
        let asker = Asker {
            clicked: None,
            ..Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store)
        };
        let source = self.sources.of(feed);
        let turn = asker.turn(source, feed).await;
        let asked = asker.ask_unless_paused(turn, source.plan(feed)).await;
        let (answer, mut turn) = asked.ok_or_else(paused)?;
        let answer = answer.and_then(successful);
        let answer = Arc::new(answer.map_err(|error| {
            self.rest(feed, &error);
            failed(error.into())
        })?);
        match asker.read(feed, &answer, &mut turn).await {
            Ok(parsed) => Ok((parsed, answer, turn)),
            Err(error) => Err((error.into(), Some(answer))),
        }
    }

    /// Lets the host of a link rest when it had too many requests, unless it said for how long.
    fn rest(&self, link: &Url, error: &FetchError) {
        if *error == FetchError::Status(429) && !self.pace.is_paused(link, None) {
            self.pace.pause(link, REST);
        }
    }

    /// Whether the feed is followed, in any spelling of its address, and its server asked for a pause,
    /// maybe before the app started.
    fn wants_pause(&self, link: &Url) -> Result<bool, StoreError> {
        let now = Timestamp::now();
        let feeds = self.store.feeds()?.into_iter();
        let mut same = feeds.filter(|feed| is_spelling_of(&feed.url, link));
        // As in a refresh, a state that cannot be read keeps nobody from asking.
        Ok(same.any(|feed| is_paused(&self.store.fetch_state(feed.id).unwrap_or_default(), now)))
    }
}

impl Look {
    fn new(url: Url, feed: ParsedFeed, now: Timestamp) -> Look {
        let mut items = feed.items;
        // As in the lists, where an entry without a date counts as new.
        items.sort_by_key(|item| Reverse(sort_date(&item.metadata, now)));
        items.truncate(MAX_ENTRIES);
        Look {
            url,
            title: start_of_words(&feed.title).unwrap_or_default(),
            entries: items.iter().map(|item| LookEntry::new(item, now)).collect(),
        }
    }
}

impl LookEntry {
    fn new(item: &ParsedItem, now: Timestamp) -> LookEntry {
        let title = item.metadata.title.as_ref();
        let title = title
            .and_then(|title| start_of_words(&title.value))
            .or_else(|| start_of_words(&plain_text(&item.blocks)))
            .or_else(|| start_of_descriptions(&item.blocks));
        LookEntry {
            title: title.unwrap_or_default(),
            published: date_of(&item.metadata).map(|date| date.min(now)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::time::Duration;

    use tokio::time::timeout;
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::fetch::Fetcher;
    use crate::pipeline::Pace;
    use crate::sources::{FeedSource, Sources};
    use crate::store::Store;

    fn refresher(allowed: HashSet<(String, u16)>) -> (Refresher, PathBuf) {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let refresher = Refresher::new(
            Arc::new(Store::open(&folder.join("test.db")).unwrap()),
            Arc::new(Fetcher::new(allowed)),
            Arc::new(Sources::built_in()),
            Arc::new(Pace::new()),
        );
        (refresher, folder)
    }

    #[test]
    fn a_host_rests_for_five_minutes_and_a_longer_pause_stays() {
        let (refresher, folder) = refresher(HashSet::new());
        let link: Url = "https://busy.example/feed".parse().unwrap();
        let busy = FetchError::Status(429);
        let minutes = || {
            let end = refresher.pace.end_of_pause(&link).unwrap();
            end.duration_since(Timestamp::now()).as_secs() / 60
        };
        refresher.rest(&link, &FetchError::Status(503));
        assert!(refresher.pace.end_of_pause(&link).is_none());
        refresher.rest(&link, &busy);
        assert_eq!(minutes(), 4, "not quite five");
        // The host said for how long.
        refresher.pace.pause(&link, Duration::from_secs(60 * 60));
        refresher.rest(&link, &busy);
        assert_eq!(minutes(), 59);
        drop(refresher);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Two of them at once could take all the memory.
    #[tokio::test]
    async fn a_look_at_a_large_feed_waits_while_another_one_is_read() {
        let server = MockServer::builder().start().await;
        let feed = format!(
            "<rss version=\"2.0\"><channel><title>Pier</title><!--{}--></channel></rss>",
            "x".repeat(5_000_001)
        );
        let feed = ResponseTemplate::new(200).set_body_raw(feed, "application/rss+xml");
        Mock::given(any()).respond_with(feed).mount(&server).await;
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let (refresher, folder) = refresher(HashSet::from([place]));
        let pace = refresher.pace.clone();
        let link: Url = server.uri().parse().unwrap();

        let other: Url = "https://other.example/feed".parse().unwrap();
        let mut reads = pace.turn(&other, Some(&FeedSource)).await;
        let large = Response {
            final_url: other,
            status: 200,
            content_type: None,
            body: " ".repeat(5_000_001),
            etag: None,
            last_modified: None,
            retry_after: None,
        };
        reads.wait_to_read(&large).await;
        let mut look = std::pin::pin!(refresher.look(&link));
        let early = timeout(Duration::from_millis(1_500), &mut look).await;
        assert!(early.is_err(), "it did not wait");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        drop(reads);
        assert_eq!(look.await.unwrap().title, "Pier");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
