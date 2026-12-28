//! Fetching a feed again, and when.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::civil::Date;
use tokio::sync::{Mutex, MutexGuard, watch};
use tokio::task::JoinSet;
use tokio::time::sleep_until;
use url::Url;
use uuid::Uuid;

use super::pace::Host;
use super::subscribe::Subscriber;
use super::{Asker, Pace, PipelineError, Turn, blocking, fetcher_for, successful};
use crate::blocks::plain_text;
use crate::extract::metadata::{Metadata, same_site, value, web_link};
use crate::extract::tags::clean_tags;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::settings::{NOT_MEASURED, automatic};
use crate::sources::{ParsedFeed, Sources};
use crate::store::{Feed, FeedError, FetchState, NewItem, Saved, Store, StoreError};

/// After the first failure of a feed.
const FAILURE_WAIT: Duration = Duration::from_secs(30 * 60);
/// Before trying again when no feed could be reached.
const OFFLINE_WAIT: Duration = Duration::from_secs(5 * 60);
/// The longest wait, whatever the server asks for.
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The least time between two calls of `news` during a refresh.
const TELL: Duration = Duration::from_secs(3);

/// How many feeds are asked in a round that worked the last time, and how many of the others. Those
/// may never answer, so such a round takes longer.
const ROUND: (usize, usize) = (50, 12);
/// How long after a feed was asked the same refresh may ask it again: the shortest
/// interval. It holds whatever the state of the feed says.
const AGAIN: Duration = Duration::from_secs(15 * 60);
/// How many of them may be on one host.
const FROM_HOST: usize = 4;
/// How many feeds that are not due are asked when no other could be reached, to find out whether this
/// computer is offline.
const PROBES: usize = 3;

/// Which feeds to refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Due,
    /// The user asked. Only a pause that a server asked for still holds.
    All,
}

/// Keeps all feeds up to date. An app has one.
///
/// A refresh works in rounds, because one feed that never answers takes 30 seconds, and there can be
/// hundreds. Between two rounds it lets go of its turn.
pub struct Refresher {
    store: Arc<Store>,
    fetcher: Arc<Fetcher>,
    sources: Arc<Sources>,
    pace: Arc<Pace>,
    /// When each feed was last asked. A round holds it, so one runs at a time.
    last: Mutex<HashMap<Uuid, Instant>>,
    /// The refreshes that the user asked for and that have not ended, by when that was.
    requested: watch::Sender<Vec<Instant>>,
}

/// Takes a request of the user back when the refresh ends, or is given up.
struct Requested<'a> {
    refresher: &'a Refresher,
    at: Instant,
}

impl Drop for Requested<'_> {
    fn drop(&mut self) {
        self.refresher.requested.send_modify(|requested| {
            if let Some(place) = requested.iter().position(|at| *at == self.at) {
                requested.swap_remove(place);
            }
        });
    }
}

/// The feeds to ask next.
struct Round {
    feeds: Vec<Uuid>,
    /// Whether these worked the last time. They come first.
    have_worked: bool,
}

/// What came of asking for a feed.
struct Fetched {
    feed: Uuid,
    reached: bool,
}

/// Tells the caller of new articles, but not too often.
struct Teller<F> {
    news: F,
    is_news: bool,
    /// When it may tell again.
    next: Instant,
}

impl Refresher {
    pub fn new(
        store: Arc<Store>,
        fetcher: Arc<Fetcher>,
        sources: Arc<Sources>,
        pace: Arc<Pace>,
    ) -> Refresher {
        Refresher {
            store,
            fetcher,
            sources,
            pace,
            last: Mutex::default(),
            requested: watch::Sender::default(),
        }
    }

    /// Refreshes feeds, and closes the day as soon as those that worked the last time were
    /// asked. Each is asked once, except that one that works is asked again when it is due again
    /// before the others are through. A feed that fails keeps its error for the list of feeds. `day` gives the local day of
    /// the moment when the refresh begins. `news` is called at most every 3 seconds while articles
    /// arrive, and not at the end: the caller tells the UI once more then, unless the answer is
    /// false, because no feed was asked.
    pub async fn refresh(
        &self,
        which: Which,
        day: impl Fn(Timestamp) -> Date,
        news: impl Fn(),
    ) -> Result<bool, StoreError> {
        let asked = Instant::now();
        let _requested = (which == Which::All).then(|| self.request(asked));
        let mut teller = Teller {
            news,
            is_news: false,
            next: asked + TELL,
        };
        let mut closed = None;
        // Until one feed is reached, this computer may be offline.
        let mut is_online = false;
        let mut unreached = HashMap::new();
        let mut last = self.turn(which, asked).await;
        let today = day(Timestamp::now());
        let mut is_my_turn = true;
        loop {
            let listed = Instant::now();
            let mut round = blocking(|| self.next_round(which, asked, &last))?;
            if !round.have_worked && closed.is_none() {
                closed = Some(blocking(|| self.store.close_day(today)));
            }
            if round.feeds.is_empty() {
                break;
            }
            if !is_my_turn {
                // Only with more to ask, because whoever waits may keep the turn for long.
                drop(last);
                last = self.turn(which, asked).await;
                is_my_turn = true;
                // Another refresh may have asked them meanwhile.
                let is_left = |feed: &Uuid| last.get(feed).is_none_or(|at| *at < listed);
                round.feeds.retain(is_left);
                if round.feeds.is_empty() {
                    continue;
                }
            }
            let start = Instant::now();
            let fetched = self.ask(round.feeds, start, &mut last, &mut teller);
            for Fetched { feed, reached } in fetched.await {
                is_online |= reached;
                if !reached {
                    unreached.insert(feed, start);
                }
            }
            is_my_turn = false;
        }
        let is_any = last.values().any(|at| *at >= asked);
        if !is_online && !unreached.is_empty() {
            let start = Instant::now();
            let probes = blocking(|| self.probes(asked, &last))?;
            let probed = self.ask(probes, start, &mut last, &mut teller).await;
            if !probed.iter().any(|probe| probe.reached) {
                unreached.extend(probed.into_iter().map(|probe| (probe.feed, start)));
                // Another refresh may have asked again meanwhile, and knows better.
                unreached.retain(|feed, start| last.get(feed).is_some_and(|at| at <= start));
                blocking(|| {
                    for feed in unreached.keys() {
                        // A feed that was removed meanwhile has no state to mend.
                        let _ = forgive_failure(*feed, &self.store);
                    }
                });
            }
        }
        closed.unwrap_or(Ok(()))?;
        Ok(is_any)
    }

    fn request(&self, at: Instant) -> Requested<'_> {
        self.requested.send_modify(|requested| requested.push(at));
        Requested {
            refresher: self,
            at,
        }
    }

    /// The turn for the next round. A refresh that the user asked for later goes first until it ends:
    /// it asks all that this one would.
    async fn turn(&self, which: Which, asked: Instant) -> MutexGuard<'_, HashMap<Uuid, Instant>> {
        let is_next = |requested: &Vec<Instant>| {
            let mut requested = requested.iter();
            requested.all(|at| which == Which::All && *at <= asked)
        };
        let mut requested = self.requested.subscribe();
        loop {
            // It fails only without a sender, which is here.
            let _ = requested.wait_for(is_next).await;
            let last = self.last.lock().await;
            if is_next(&self.requested.borrow()) {
                return last;
            }
        }
    }

    /// The feeds of the next round.
    fn next_round(
        &self,
        which: Which,
        asked: Instant,
        last: &HashMap<Uuid, Instant>,
    ) -> Result<Round, StoreError> {
        let (now, clock) = (Timestamp::now(), Instant::now());
        let (mut worked, mut others) = (Vec::new(), Vec::new());
        for (feed, state) in self.unpaused(now)? {
            let (is_due, has_worked) = (is_due(&state, now), has_worked(&state));
            let last = last.get(&feed.id).copied();
            if (which == Which::All || is_due) && is_open(asked, last, clock, is_due && has_worked)
            {
                match has_worked {
                    true => worked.push(feed),
                    false => others.push(feed),
                }
            }
        }
        let have_worked = !worked.is_empty();
        let (feeds, size) = match have_worked {
            true => (worked, ROUND.0),
            false => (others, ROUND.1),
        };
        let mut hosts = HashMap::new();
        let feeds = feeds.into_iter().filter(|feed| {
            let count = hosts.entry(Host::of(&feed.url)).or_insert(0);
            *count += 1;
            *count <= FROM_HOST
        });
        Ok(Round {
            feeds: feeds.take(size).map(|feed| feed.id).collect(),
            have_worked,
        })
    }

    /// Some feeds that worked and are not due.
    fn probes(
        &self,
        asked: Instant,
        last: &HashMap<Uuid, Instant>,
    ) -> Result<Vec<Uuid>, StoreError> {
        let feeds = self.unpaused(Timestamp::now())?.into_iter();
        let feeds = feeds.filter(|(feed, _)| last.get(&feed.id).is_none_or(|at| *at < asked));
        let worked = feeds.filter(|(_, state)| state.last_error.is_none());
        Ok(worked.take(PROBES).map(|(feed, _)| feed.id).collect())
    }

    /// The feeds whose server wants no pause.
    fn unpaused(&self, now: Timestamp) -> Result<Vec<(Feed, FetchState)>, StoreError> {
        let feeds = self.store.feeds()?.into_iter().map(|feed| {
            // A state that cannot be read must not keep a feed from being asked.
            let state = self.store.fetch_state(feed.id).unwrap_or_default();
            (feed, state)
        });
        Ok(feeds.filter(|(_, state)| !is_paused(state, now)).collect())
    }

    /// Asks for these feeds, a few at once. One that panics stops no other, and is left out.
    async fn ask(
        &self,
        feeds: Vec<Uuid>,
        start: Instant,
        last: &mut HashMap<Uuid, Instant>,
        teller: &mut Teller<impl Fn()>,
    ) -> Vec<Fetched> {
        let mut tasks = JoinSet::new();
        for feed in feeds {
            last.insert(feed, start);
            let (store, fetcher) = (self.store.clone(), self.fetcher.clone());
            let (sources, pace) = (self.sources.clone(), self.pace.clone());
            tasks.spawn(async move {
                let asker = Asker {
                    in_round: true,
                    ..Asker::new(&fetcher, &sources, &pace, &store)
                };
                // The store keeps the error.
                (feed, asker.refresh(feed).await)
            });
        }
        let mut fetched = Vec::new();
        loop {
            tokio::select! {
                ended = tasks.join_next() => match ended {
                    Some(Ok((feed, refreshed))) => {
                        let reached = was_reached(&refreshed);
                        fetched.push(Fetched { feed, reached });
                        teller.is_news |= refreshed.is_ok_and(|new| new.created + new.updated > 0);
                    }
                    Some(Err(_)) => {}
                    None => return fetched,
                },
                () = sleep_until(teller.next.into()), if teller.is_news => {
                    (teller.news)();
                    teller.is_news = false;
                    teller.next = Instant::now() + TELL;
                }
            }
        }
    }

    /// The turn to refresh, or `None` while a round runs. Adding a feed that is already there holds
    /// it.
    pub fn try_start(&self) -> Option<impl Drop + '_> {
        self.last.try_lock().ok()
    }

    /// Waits for the round that runs, and keeps the next from starting while the result lives. The
    /// restart of an update holds it.
    pub async fn wait(&self) -> impl Drop + '_ {
        self.last.lock().await
    }

    /// Subscribes to the feed behind a link. `allowed` is the host and port on a private network that
    /// the user confirmed for it, which only a feed on that host gets. A feed that is there is not
    /// asked while a round runs or its server wants a pause.
    pub async fn subscribe(
        &self,
        link: &Url,
        allowed: Option<(String, u16)>,
    ) -> Result<Uuid, PipelineError> {
        let asker = Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store);
        let subscriber = Subscriber::new(asker, allowed, Some(&self.last));
        subscriber.subscribe(link).await
    }
}

/// Whether a refresh that began at `asked` still has to ask a feed that was last asked at `last`.
/// `is_ready` is whether it works and is due: a refresh with many dead feeds takes hours, and those
/// that work must not wait for its end.
fn is_open(asked: Instant, last: Option<Instant>, clock: Instant, is_ready: bool) -> bool {
    last.is_none_or(|last| last < asked || (is_ready && clock.duration_since(last) >= AGAIN))
}

/// Whether a feed worked the last time, as far as that depends on the feed: while this computer was
/// offline, each keeps the error but not the failure.
fn has_worked(state: &FetchState) -> bool {
    let is_measured = state.interval.is_some();
    state.next_at.is_some() && state.failures == 0 && (state.last_error.is_none() || is_measured)
}

/// How many entries of a feed were new, changed or the same. All are zero when the server says
/// that nothing changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refresh {
    pub created: u32,
    pub updated: u32,
    pub unchanged: u32,
}

/// Fetches a feed now and saves what changed. The caller decides when: see `is_due`. For a program
/// that does this once: an app has a `Refresher`, whose requests wait for each other.
pub async fn refresh(feed: Uuid, f: &Fetcher, s: &Store) -> Result<Refresh, PipelineError> {
    let (sources, pace) = (Arc::new(Sources::built_in()), Pace::new());
    let asker = Asker::new(f, &sources, &pace, s);
    asker.refresh(feed).await
}

impl Asker<'_> {
    async fn refresh(&self, feed: Uuid) -> Result<Refresh, PipelineError> {
        let s = self.store;
        let link = s.feed(feed)?.ok_or(StoreError::NotFound)?.url;
        let state = s.fetch_state(feed)?;
        // For this feed alone. Any other that leads to the same host is still refused.
        let allowed = match s.feed_options(feed) {
            Ok(options) => options.allowed_host,
            Err(StoreError::NotFound) => None,
            Err(error) => return Err(error.into()),
        };
        let own = allowed.map(fetcher_for);
        let asker = Asker {
            fetcher: own.as_ref().unwrap_or(self.fetcher),
            ..*self
        };

        let source = self.sources.of(&link);
        let request = Request {
            etag: state.etag.clone(),
            last_modified: state.last_modified.clone(),
            ..source.plan(&link)
        };
        let (answer, turn) = asker.ask(source, request).await;
        let asked = answer.as_ref().ok().and_then(|answer| answer.retry_after);
        let refreshed = match answer {
            Ok(answer) if answer.status == 304 => {
                blocking(|| unchanged(feed, &state, &answer, s)).map_err(PipelineError::from)
            }
            Ok(answer) => asker.read_and_save(feed, &link, &state, answer, turn).await,
            Err(error) => Err(error.into()),
        };
        if let Err(error) = &refreshed {
            let failed = failed(state.clone(), error.into(), asked);
            s.finish_fetch(feed, &state, failed)?;
        }
        refreshed
    }

    async fn read_and_save(
        &self,
        feed: Uuid,
        link: &Url,
        started: &FetchState,
        answer: Response,
        turn: Turn<'_>,
    ) -> Result<Refresh, PipelineError> {
        let answer = Arc::new(successful(answer)?);
        let parsed = self.read(link, &answer).await?;
        // Without more to ask, the place in the round is held until all is saved.
        let (parsed, _turn) = self.add_more(link, parsed, turn).await;
        let settled = blocking(|| self.store.settle_address(feed, &answer.final_url))?;
        if settled == feed {
            return save_feed(feed, started, parsed, &answer, self.store);
        }
        let started = self.store.fetch_state(settled)?;
        save_feed(settled, &started, parsed, &answer, self.store)
    }
}

/// The server says that nothing changed since the last answer.
fn unchanged(
    feed: Uuid,
    started: &FetchState,
    answer: &Response,
    s: &Store,
) -> Result<Refresh, StoreError> {
    // Another feed that has this address goes on by itself.
    if s.settle_address(feed, &answer.final_url)? == feed {
        let wait = s.interval_in_use(feed, started.interval)?;
        let state = worked(started.clone(), wait, answer.retry_after);
        s.finish_fetch(feed, started, state)?;
    }
    Ok(Refresh::default())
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

/// Saves the items, and then when to fetch again. `started` is the state that the fetch started from.
pub(super) fn save_feed(
    feed: Uuid,
    started: &FetchState,
    parsed: ParsedFeed,
    response: &Response,
    s: &Store,
) -> Result<Refresh, PipelineError> {
    let stored = s.feed(feed)?.ok_or(StoreError::NotFound)?;
    // The feed's own, before redirects.
    let link = &stored.url;
    // They describe the copy of the site that answered, and only the feed's own gets them back.
    let mut can_skip = response.final_url.origin() == link.origin();
    let mut counts = Refresh::default();
    // Only the site, because the rest of the address may be private.
    let origin = web_link(&response.final_url, "/");
    let dates = parsed.items.iter().filter_map(|item| {
        let Metadata {
            published, updated, ..
        } = &item.metadata;
        value(published).or(value(updated)).map(|date| date.at)
    });
    let measured = automatic(dates, Timestamp::now());
    // A feed that is empty for a day, as some are at weekends, still posts as often as before.
    let measured = measured.or(started.interval).unwrap_or(NOT_MEASURED);
    blocking(|| {
        // First, so that no page is fetched in between.
        s.set_no_pages(feed, parsed.no_pages)?;
        if stored.title.is_empty() {
            s.fill_feed(feed, &parsed.title, parsed.site.as_ref())?;
        }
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
            discussion: item.discussion,
            points: item.points,
            origin: origin.clone(),
        });
        for saved in s.save_items(items.collect(), Some(&response.final_url))? {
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
            moved_to: origin.clone().filter(|site| !same_site(link, site)),
            interval: Some(measured),
            ..FetchState::default()
        };
        let wait = s.interval_in_use(feed, Some(measured))?;
        // Last, so that a failure above does not hide the items behind a 304.
        s.finish_fetch(feed, started, worked(state, wait, response.retry_after))?;
        Ok(counts)
    })
}

/// The state after a fetch that worked. `wait` is the interval in use, and `asked` the pause that the
/// server asked for.
fn worked(state: FetchState, wait: Duration, asked: Option<Duration>) -> FetchState {
    FetchState {
        last_error: None,
        failures: 0,
        next_at: Some(after(wait.max(asked.unwrap_or_default()))),
        paused_until: asked.map(after),
        ..state
    }
}

/// The state after a fetch that failed: how often in a row, why, and when to try again. That is in 30
/// minutes, doubled for each failure after the first. A server can ask for more.
fn failed(state: FetchState, error: FeedError, asked: Option<Duration>) -> FetchState {
    let doublings = state.failures.min(10);
    let wait = FAILURE_WAIT * 2_u32.pow(doublings);
    FetchState {
        failures: state.failures.saturating_add(1),
        last_error: Some(error),
        ..worked(state, wait, asked)
    }
}

fn after(wait: Duration) -> Timestamp {
    Timestamp::now() + wait.min(MAX_WAIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_refresh_asks_a_feed_again_when_it_is_due_again() {
        let asked = Instant::now();
        let later = |minutes: u64| asked + Duration::from_secs(60 * minutes);
        // Not asked yet by this refresh.
        assert!(is_open(asked, None, asked, false));
        assert!(is_open(later(1), Some(asked), later(1), false));
        // A feed that fails, or is not due, is asked once.
        assert!(!is_open(asked, Some(later(1)), later(90), false));
        assert!(is_open(asked, Some(later(1)), later(16), true));
        // Also when its state could not be saved, and it still looks due.
        assert!(!is_open(asked, Some(later(1)), later(15), true));
    }
}
