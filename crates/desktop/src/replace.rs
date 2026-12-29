//! A look at a feed of the catalogue, and another feed in the place of one that stopped.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use feedstone_core::{
    catalogue::{CatalogueFeed, feeds},
    pipeline::{Look, PipelineError, Refresher},
    store::Replaced,
};
use jiff::Timestamp;
use tokio::{sync::Semaphore, time::timeout};
use url::Url;
use uuid::Uuid;

use crate::{
    api::{self, ErrorCode, LookEntry, Replacement},
    backend::{Backend, lock, parse_id},
};

/// How many looks ask at a time. Fewer would let two silent sites hold up all others, and `Pace` keeps
/// them from being too many for one host.
const AT_A_TIME: usize = 6;
/// How many looks are remembered, and for how long.
const REMEMBERED: usize = 20;
const FRESH: Duration = Duration::from_secs(10 * 60);
/// For a look with its waits: for the looks before it, for its host, and for the answer.
const TIME: Duration = Duration::from_secs(60);

type Answer<T> = Result<T, ErrorCode>;

/// The last answer for a key. Whoever asks holds the lock, and others wait for it.
type Last<T> = Arc<tokio::sync::Mutex<Option<Given<T>>>>;

struct Given<T> {
    answer: Answer<T>,
    /// Tells whether a click came before it.
    at: Instant,
    /// The same by the clock, which goes on while the computer sleeps.
    time: Timestamp,
}

impl<T> Given<T> {
    /// A time ahead of the clock is from a wrong one.
    fn is_fresh(&self) -> bool {
        let age = Duration::try_from(Timestamp::now().duration_since(self.time));
        self.answer.is_ok() && age.is_ok_and(|age| age < FRESH)
    }
}

/// The looks since the app started. Only in memory.
pub(crate) struct Looks<K, T> {
    /// The last used at the end.
    last: Mutex<Vec<(K, Last<T>)>>,
    places: Semaphore,
    time: Duration,
}

impl<K, T> Default for Looks<K, T> {
    fn default() -> Self {
        Looks {
            last: Mutex::default(),
            places: Semaphore::new(AT_A_TIME),
            time: TIME,
        }
    }
}

impl<K: Copy + PartialEq, T: Clone> Looks<K, T> {
    /// Asks, unless there was an answer a short time ago. Several clicks while it is asked share the
    /// answer, also when it is an error. An error is not remembered for later ones.
    async fn look(&self, key: K, ask: impl Future<Output = Result<T, PipelineError>>) -> Answer<T> {
        let clicked = Instant::now();
        let last = self.last(key);
        let mut last = last.lock().await;
        if let Some(given) = &*last
            && (given.at >= clicked || given.is_fresh())
        {
            return given.answer.clone();
        }
        let ask = async {
            // It is never closed.
            let _place = self.places.acquire().await;
            ask.await
        };
        let answer = match timeout(self.time, ask).await {
            Ok(answer) => answer.map_err(ErrorCode::from),
            Err(_) => Err(ErrorCode::Timeout),
        };
        *last = Some(Given {
            answer: answer.clone(),
            at: Instant::now(),
            time: Timestamp::now(),
        });
        answer
    }

    fn last(&self, key: K) -> Last<T> {
        let mut all = lock(&self.last);
        let known = all.iter().position(|(other, _)| *other == key);
        let last = known.map(|at| all.remove(at).1).unwrap_or_default();
        all.push((key, last.clone()));
        if all.len() > REMEMBERED {
            // Not one that is asked now, or a click on it would ask again.
            let mut surplus = all.len() - REMEMBERED;
            all.retain(|(_, last)| {
                let goes = surplus > 0 && Arc::strong_count(last) == 1;
                surplus -= usize::from(goes);
                !goes
            });
        }
        last
    }
}

/// What happened with stopped feeds since the app started, by their IDs. Only in memory: after a restart
/// the site is asked again, and nobody sees the message with Undo.
#[derive(Default)]
pub(crate) struct Replacing {
    looks: Looks<Uuid, Option<Replacement>>,
    /// What their sites named, for as long as the app runs: the UI still shows it.
    found: Mutex<HashMap<Uuid, Url>>,
    /// The oldest first.
    done: Mutex<Vec<Replaced>>,
}

async fn entries(refresher: &Refresher, feed: &Url) -> Result<Vec<LookEntry>, PipelineError> {
    let look = refresher.look(feed).await?;
    Ok(look.entries.into_iter().map(LookEntry::from).collect())
}

impl From<&CatalogueFeed> for Replacement {
    /// With the host that the catalogue shows too.
    fn from(feed: &CatalogueFeed) -> Self {
        Replacement {
            title: feed.title.clone(),
            host: feed.site.host_str().unwrap_or_default().to_owned(),
            link: feed.url.to_string(),
        }
    }
}

impl From<Look> for Replacement {
    fn from(look: Look) -> Self {
        let host = look.url.host_str().unwrap_or_default().to_owned();
        Replacement {
            title: if look.title.is_empty() {
                host.clone()
            } else {
                look.title
            },
            host,
            link: look.url.into(),
        }
    }
}

impl Backend {
    /// The newest titles of a feed of the catalogue. Its site is asked.
    pub async fn look_at_catalogue(&self, id: &str) -> Answer<Vec<LookEntry>> {
        let feed = feeds().iter().find(|feed| feed.id == id);
        let feed = feed.ok_or(ErrorCode::NotFound)?;
        let ask = entries(&self.refresher, &feed.url);
        self.looks.look(&feed.id, ask).await
    }

    /// Asks the site of a stopped feed for another one.
    pub async fn find_replacement(&self, id: &str) -> Answer<Option<Replacement>> {
        let id = parse_id(id)?;
        // It may have been removed since the last answer, or work again.
        self.feed(id)?.stopped.ok_or(ErrorCode::NotFound)?;
        let ask = async {
            let look = self.refresher.find_on_site(id).await?;
            if let Some(look) = &look {
                lock(&self.replacing.found).insert(id, look.url.clone());
            }
            Ok(look.map(Replacement::from))
        };
        self.replacing.looks.look(id, ask).await
    }

    /// Follows the feed at this link in the place of a stopped one. Only a link that was offered for it
    /// counts.
    pub async fn replace_feed(self: &Arc<Self>, id: &str, link: &str) -> Answer<api::Replaced> {
        let old = parse_id(id)?;
        let known = self.store.replacement(old)?;
        let found = lock(&self.replacing.found).get(&old).cloned();
        let mut offered = known.map(|feed| feed.url.clone()).into_iter().chain(found);
        let link = offered.find(|offered| offered.as_str() == link);
        let link = link.ok_or(ErrorCode::NotFound)?;
        let replaced = self.refresher.replace(old, &link).await?;
        let (new, was_there) = (replaced.new, replaced.was_there());
        lock(&self.replacing.done).push(replaced);
        self.brought();
        Ok(api::Replaced {
            feed: self.feed(new)?,
            was_there,
        })
    }

    /// Takes back `replace_feed`, as long as the app runs. One that failed can be repeated, and one more
    /// than needed changes nothing. The UI takes back the newest first. Two replacements by the same feed
    /// can also be taken back in the other order: see `Store::undo_one_of`.
    pub fn undo_replace(self: &Arc<Self>, id: &str) -> Answer<()> {
        let old = parse_id(id)?;
        let mut done = lock(&self.replacing.done);
        match done.iter().rposition(|one| one.old == old) {
            Some(at) => self.give_back(|store| store.undo_one_of(&mut done, at)),
            None => self.feed(old).map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use feedstone_core::{fetch::Fetcher, pipeline::Pace, sources::Sources, store::Store};
    use tokio::task::JoinSet;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

    use super::*;

    const FEED: &str = "<rss version=\"2.0\"><channel><title>Pier</title>
        <item><title>One</title><link>https://pier.example/1?key=2</link>
        <pubDate>01 Mar 2024 10:00:00 GMT</pubDate></item>
        <item><description>First words</description></item></channel></rss>";
    const IDS: [&str; 22] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v",
    ];

    /// A server that answers every request like this, and what asks it.
    struct Site {
        server: MockServer,
        refresher: Refresher,
        looks: Looks<&'static str, Vec<LookEntry>>,
        folder: PathBuf,
    }

    impl Site {
        async fn new(answer: ResponseTemplate) -> Site {
            let server = MockServer::builder().start().await;
            Mock::given(any()).respond_with(answer).mount(&server).await;
            let place = ("127.0.0.1".to_owned(), server.address().port());
            let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
            std::fs::create_dir(&folder).unwrap();
            let refresher = Refresher::new(
                Arc::new(Store::open(&folder.join("feedstone.db")).unwrap()),
                Arc::new(Fetcher::new(HashSet::from([place]))),
                Arc::new(Sources::built_in()),
                Arc::new(Pace::new()),
            );
            Site {
                server,
                refresher,
                looks: Looks::default(),
                folder,
            }
        }

        async fn look(&self, id: &'static str) -> Answer<Vec<LookEntry>> {
            let feed = format!("{}/{id}", self.server.uri()).parse().unwrap();
            self.looks.look(id, entries(&self.refresher, &feed)).await
        }

        async fn hits(&self) -> usize {
            self.server.received_requests().await.unwrap().len()
        }

        /// Asks for the first feed twenty times at once. The tests run on one thread, so each click
        /// stands in line before the first gets its answer.
        async fn click(self: &Arc<Self>) -> Vec<Answer<Vec<LookEntry>>> {
            let mut clicks = JoinSet::new();
            for _ in 0..20 {
                let site = self.clone();
                clicks.spawn(async move { site.look("a").await });
            }
            clicks.join_all().await
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn ok() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_raw(FEED, "application/rss+xml")
    }

    #[tokio::test]
    async fn twenty_clicks_ask_once() {
        let site = Arc::new(Site::new(ok()).await);
        let answers = site.click().await;
        assert_eq!((answers.len(), site.hits().await), (20, 1));
        // Without a link, and without the address of the feed.
        let expected = serde_json::json!([
            { "title": "First words", "published": null },
            { "title": "One", "published": "2024-03-01T10:00:00Z" },
        ]);
        for answer in answers {
            assert_eq!(serde_json::to_value(answer.unwrap()).unwrap(), expected);
        }
        // Also later, as when the user left the screen and came back.
        site.look("a").await.unwrap();
        assert_eq!(site.hits().await, 1);
    }

    #[tokio::test]
    async fn clicks_share_a_failure_and_a_later_one_asks_again() {
        let site = Arc::new(Site::new(ResponseTemplate::new(500)).await);
        for answer in site.click().await {
            assert_eq!(answer.err(), Some(ErrorCode::Server));
        }
        assert_eq!(site.hits().await, 1);
        assert!(site.look("a").await.is_err());
        assert_eq!(site.hits().await, 2);
    }

    #[tokio::test]
    async fn the_last_twenty_looks_are_remembered_for_ten_minutes() {
        let site = Site::new(ok()).await;
        for id in &IDS[..20] {
            site.look(id).await.unwrap();
        }
        // The first is used again, so the second goes.
        site.look("a").await.unwrap();
        site.look("u").await.unwrap();
        assert_eq!(lock(&site.looks.last).len(), REMEMBERED);
        site.look("a").await.unwrap();
        assert_eq!(site.hits().await, 21);
        site.look("b").await.unwrap();
        assert_eq!(site.hits().await, 22);

        // By the clock, which goes on while the computer sleeps.
        let old = Timestamp::now() - FRESH;
        site.looks.last("a").lock().await.as_mut().unwrap().time = old;
        site.look("a").await.unwrap();
        assert_eq!(site.hits().await, 23);
        // Nor does one from a clock that was ahead stay for longer.
        let ahead = Timestamp::now() + FRESH;
        site.looks.last("a").lock().await.as_mut().unwrap().time = ahead;
        site.look("a").await.unwrap();
        assert_eq!(site.hits().await, 24);
    }

    /// Or a click on it would ask again. After many clicks at once only twenty stay.
    #[tokio::test]
    async fn a_look_that_is_asked_now_is_never_forgotten() {
        let site = Site::new(ok()).await;
        let asked: Vec<_> = IDS.iter().map(|id| site.looks.last(id)).collect();
        for (id, last) in IDS.iter().zip(&asked) {
            assert!(Arc::ptr_eq(last, &site.looks.last(id)), "{id}");
        }
        drop(asked);
        site.looks.last("a");
        assert_eq!(lock(&site.looks.last).len(), REMEMBERED);
    }

    #[tokio::test]
    async fn a_look_that_waits_too_long_gives_up_and_leaves_its_place() {
        let mut site = Site::new(ok()).await;
        site.looks.time = Duration::from_millis(100);
        let places = site
            .looks
            .places
            .acquire_many(AT_A_TIME as u32)
            .await
            .unwrap();
        assert_eq!(site.look("a").await.err(), Some(ErrorCode::Timeout));
        assert_eq!(site.hits().await, 0);
        drop(places);
        site.looks.time = TIME;
        assert!(site.look("a").await.is_ok());
        assert_eq!(site.looks.places.available_permits(), AT_A_TIME);
    }

    /// Fewer would let two silent sites hold up all others.
    #[tokio::test]
    async fn six_looks_ask_at_a_time() {
        let looks = Arc::new(Looks::<usize, ()>::default());
        let (asking, gate) = (Arc::new(AtomicUsize::new(0)), Arc::new(Semaphore::new(0)));
        let mut clicks = JoinSet::new();
        for id in 0..10 {
            let (looks, asking, gate) = (looks.clone(), asking.clone(), gate.clone());
            clicks.spawn(async move {
                let ask = async {
                    asking.fetch_add(1, Ordering::SeqCst);
                    let _ = gate.acquire().await;
                    Ok(())
                };
                looks.look(id, ask).await
            });
        }
        // The tests run on one thread, so by then each has gone as far as it can.
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        assert_eq!(asking.load(Ordering::SeqCst), 6);
        gate.close();
        assert!(clicks.join_all().await.iter().all(Result::is_ok));
        assert_eq!(asking.load(Ordering::SeqCst), 10);
    }

    #[tokio::test]
    async fn an_answer_that_fails_has_its_code() {
        for (answer, code) in [
            (ResponseTemplate::new(404), ErrorCode::NotFound),
            (ResponseTemplate::new(410), ErrorCode::Gone),
            (ResponseTemplate::new(403), ErrorCode::Refused),
            (ResponseTemplate::new(503), ErrorCode::Server),
            (
                ResponseTemplate::new(200).set_body_string("<p>Log in"),
                ErrorCode::NotAFeed,
            ),
            (
                ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:1/feed"),
                ErrorCode::BlockedAddress,
            ),
        ] {
            let site = Site::new(answer).await;
            assert_eq!(site.look("a").await.err(), Some(code));
        }
        let site = Site::new(ResponseTemplate::new(503).insert_header("retry-after", "60")).await;
        for code in [ErrorCode::Server, ErrorCode::Refused] {
            assert_eq!(site.look("a").await.err(), Some(code));
        }
        assert_eq!(site.hits().await, 1, "it wants a pause");
    }
}
