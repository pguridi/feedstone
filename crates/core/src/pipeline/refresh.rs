//! Fetching a feed again, and when.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Mutex, MutexGuard, Notify, watch};
use tokio::task::{Id, JoinSet};
use tokio::time::sleep_until;
use url::Url;
use uuid::Uuid;

use super::pace::{FOR_HOST, Host, SILENT};
use super::stopped::{Sign, forget_try, next_try, reason, sign_of};
use super::subscribe::Subscriber;
use super::{
    Asker, MAX_WAIT, Pace, PipelineError, Turn, after, blocking, fetcher_for, has_come,
    longest_wait, successful,
};
use crate::blocks::plain_text;
use crate::extract::metadata::{date_of, same_site, site_of, value};
use crate::extract::tags::clean_tags;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::settings::{NOT_MEASURED, automatic};
use crate::sources::{ParsedFeed, Sources};
use crate::store::{
    Failing, Feed, FeedError, FetchState, NewItem, Saved, Store, StoreError, Traits,
};

/// After the first failure of a feed.
const FAILURE_WAIT: Duration = Duration::from_secs(30 * 60);
/// Before trying again when no feed could be reached.
const OFFLINE_WAIT: Duration = Duration::from_secs(5 * 60);

/// The usual least time between two calls of `news` during a refresh.
const TELL: Duration = Duration::from_secs(3);

/// How many feeds stand in line or are asked that worked the last time, and how many of the others.
/// More than there are places, because some wait for a source or for a silent server.
const UNDER_WAY: (usize, usize) = (50, 12 + SILENT);
/// How many of them may be on one host: as many as it is asked for at a time. Those that wait for a
/// silent host would fill the line.
const FROM_HOST: usize = FOR_HOST;
/// How many that come later go before a feed that may never answer. With those that stand in line
/// already, at most 250 that work do: slow ones must not keep new ones out for good.
const LATER: u64 = 200;
/// The list of what is left is made again when another feed is due, but at least and at most this long
/// after the last time: it reads each feed, and some things change without a sign.
const LISTED: (SignedDuration, SignedDuration) =
    (SignedDuration::from_secs(1), SignedDuration::from_secs(60));
/// How long an automatic refresh leaves a feed alone that was asked: the shortest interval. It holds
/// whatever the state of the feed says, which cannot be saved on a full disk.
const AGAIN: Duration = Duration::from_secs(15 * 60);
/// How many feeds that are not due are asked when no other could be reached, to find out whether this
/// computer is offline.
const PROBES: usize = 3;
/// How long a feed that worked is a witness that the network does: see `Refresher::count`.
const WITNESS: Duration = Duration::from_secs(60 * 60);

/// Which feeds to refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Due,
    /// The user asked. Only a pause that a server asked for still holds, and a stopped feed keeps its
    /// month.
    All,
}

/// A refresh that was asked for.
#[derive(Clone, Copy)]
struct Run {
    which: Which,
    asked: Instant,
}

impl Run {
    /// When the user asked, or `None` when the app refreshes by itself.
    fn clicked(self) -> Option<Instant> {
        (self.which == Which::All).then_some(self.asked)
    }

    /// Whether it goes before all these requests.
    fn is_next(self, requested: &[Instant]) -> bool {
        let mut requested = requested.iter();
        requested.all(|at| self.which == Which::All && *at <= self.asked)
    }
}

/// Keeps all feeds up to date. An app has one.
///
/// A refresh asks a few feeds at a time, and the next one as soon as one ends or its server says
/// nothing for some seconds: one that never answers takes 30 seconds, and there can be hundreds. When
/// somebody else needs its turn, it starts no more feeds, and lets go of the turn once those that are
/// asked have ended.
pub struct Refresher {
    pub(super) store: Arc<Store>,
    pub(super) fetcher: Arc<Fetcher>,
    pub(super) sources: Arc<Sources>,
    pub(super) pace: Arc<Pace>,
    /// A refresh holds it while it asks, so one runs at a time.
    pub(super) asks: Mutex<Asks>,
    /// When the user asked for each refresh that has not ended, and when each `wait` began that has no
    /// turn yet.
    pub(super) requested: watch::Sender<Vec<Instant>>,
    /// Told when there may be new feeds, for the refresh that runs.
    pub(super) added: Notify,
    pub(super) was_offline: AtomicBool,
    tell: Duration,
}

/// What was asked since the app started.
#[derive(Default)]
pub(super) struct Asks {
    last: HashMap<Uuid, Asked>,
    /// When a feed was last reached.
    reached: Option<Timestamp>,
    /// When feeds that worked before failed for the first time since then.
    failed: HashMap<Uuid, Timestamp>,
    /// When a feed of each host last worked, and the address of that feed.
    worked: HashMap<Host, (Url, Timestamp)>,
}

impl Asks {
    /// Whether a feed was not asked since then.
    fn is_left(&self, feed: Uuid, since: Instant) -> bool {
        self.last.get(&feed).is_none_or(|last| last.at < since)
    }
}

/// When a feed was last asked.
struct Asked {
    at: Instant,
    /// By the clock, which goes on while the computer sleeps. `None` when the feed may be asked again
    /// as soon as it is due.
    time: Option<Timestamp>,
}

/// Takes a request back when it ends, or is given up.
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

/// A feed that has yet to be asked.
struct Next {
    feed: Feed,
    kind: Kind,
    errand: Errand,
    /// Whether it was never asked before.
    is_unchecked: bool,
}

impl Next {
    /// One that is asked out of turn.
    fn again((feed, state): (Feed, FetchState), errand: Errand) -> Next {
        Next {
            feed,
            kind: Kind::Again,
            errand,
            is_unchecked: state.next_at.is_none(),
        }
    }
}

/// Why a feed is open to a refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It worked the last time. The day waits for these.
    First,
    /// It had its turn, and is due again.
    Again,
    /// It failed the last time, or was never asked, so it may never answer.
    Unsure,
}

impl Kind {
    /// How many like it may be under way.
    fn most(self) -> usize {
        match self {
            Kind::First | Kind::Again => UNDER_WAY.0,
            Kind::Unsure => UNDER_WAY.1,
        }
    }
}

/// Why a feed is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Errand {
    /// It is its turn.
    Turn,
    /// The user asks for a stopped feed. `accept` also takes one that seems to be another feed now.
    Retry { accept: bool },
    /// To find out whether this computer is offline.
    Probe,
    /// To find out whether others fail by themselves: see `Refresher::find_witness`.
    Witness,
}

impl Errand {
    /// Whether a failure is kept, as one of the feed. A click without a network must not hide why the feed
    /// stopped, nor put off its next try. Behind the login page of a hotel each feed that is asked out
    /// of turn would look like a dead one. A probe without an answer is
    /// forgiven with the others, or gets its state back when another one has an answer.
    fn may_fail(self, reached: bool) -> bool {
        match self {
            Errand::Turn => true,
            Errand::Retry { .. } => reached,
            Errand::Probe => !reached,
            Errand::Witness => false,
        }
    }
}

/// What is left to ask.
#[derive(Default)]
struct Left {
    /// Those that worked the last time.
    working: VecDeque<Next>,
    unsure: VecDeque<Next>,
    /// When the next feed that works is due.
    next_due: Option<Timestamp>,
    /// Whether a feed waits for the network since a refresh found this computer offline. Narrower than
    /// `Store::hasten_offline`: a server that failed once must not keep the day open.
    has_offline: bool,
}

impl Left {
    fn is_empty(&self) -> bool {
        self.working.is_empty() && self.unsure.is_empty()
    }

    /// Those that go first, or the others.
    fn of(&mut self, kind: Kind) -> &mut VecDeque<Next> {
        match kind {
            Kind::Unsure => &mut self.unsure,
            Kind::First | Kind::Again => &mut self.working,
        }
    }
}

/// A feed that stands in line or is asked.
struct UnderWay {
    next: Next,
    host: Host,
    asked: Asked,
}

/// A feed that was asked.
struct Ended {
    feed: Uuid,
    start: Instant,
    reached: bool,
}

/// How the turn of a feed ended.
enum Outcome {
    Asked(Result<Refresh, PipelineError>),
    /// It left the line, or its host wants a pause.
    NotAsked,
    /// It was removed meanwhile.
    Removed,
    /// The database could not tell whether to ask it.
    Failed(StoreError),
}

/// The feeds that are under way.
#[derive(Default)]
struct Asking {
    tasks: JoinSet<Outcome>,
    feeds: HashMap<Id, UnderWay>,
    /// Those that failed in this refresh, with their hosts, and what that says about each.
    signs: HashMap<Uuid, (Host, Sign)>,
}

impl Asking {
    fn is_full(&self, kind: Kind) -> bool {
        let is_unsure = kind == Kind::Unsure;
        let same = self.feeds.values();
        let same = same.filter(|feed| (feed.next.kind == Kind::Unsure) == is_unsure);
        same.count() >= kind.most()
    }

    /// Waits for the next feed that ends, and tells of new articles meanwhile. `None` when nobody knows
    /// whether a feed was reached: it was not asked, or its task panicked. An error when the database
    /// could not tell whether to ask it.
    async fn ended(
        &mut self,
        left: &mut Left,
        asks: &mut Asks,
        teller: &mut Teller<impl Fn()>,
    ) -> Result<Option<Ended>, StoreError> {
        let ended = loop {
            tokio::select! {
                ended = self.tasks.join_next_with_id() => break ended,
                () = sleep_until(teller.next.into()), if teller.is_news => {
                    (teller.news)();
                    teller.is_news = false;
                    teller.next = Instant::now() + teller.tell;
                }
            }
        };
        let (id, outcome) = match ended {
            None => return Ok(None),
            Some(Ok((id, outcome))) => (id, Some(outcome)),
            // A panic stops no other feed.
            Some(Err(error)) => (error.id(), None),
        };
        let Some(UnderWay { next, host, asked }) = self.feeds.remove(&id) else {
            return Ok(None);
        };
        let (feed, start) = (next.feed.id, asked.at);
        if matches!(outcome, None | Some(Outcome::Asked(_))) {
            asks.last.insert(feed, asked);
        }
        match outcome {
            Some(Outcome::Asked(refreshed)) => {
                let reached = was_reached(&refreshed);
                if reached {
                    asks.reached = Some(Timestamp::now());
                }
                match &refreshed {
                    Ok(_) => {
                        let worked = (next.feed.url, Timestamp::now());
                        asks.worked.insert(host, worked);
                    }
                    Err(error) => {
                        if next.errand.may_fail(reached)
                            && let Some(sign) = sign_of(error)
                        {
                            self.signs.insert(feed, (host, sign));
                        }
                    }
                }
                // Whoever counts the new feeds hears of one that brings nothing, too.
                teller.is_news |=
                    next.is_unchecked || refreshed.is_ok_and(|new| new.created + new.updated > 0);
                Ok(Some(Ended {
                    feed,
                    start,
                    reached,
                }))
            }
            Some(Outcome::NotAsked) => {
                left.of(next.kind).push_front(next);
                Ok(None)
            }
            Some(Outcome::Failed(error)) => Err(error),
            Some(Outcome::Removed) | None => Ok(None),
        }
    }
}

/// Tells the caller of new articles, but not too often.
struct Teller<F> {
    news: F,
    is_news: bool,
    /// When it may tell again.
    next: Instant,
    /// The least time between two calls of `news`.
    tell: Duration,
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
            asks: Mutex::default(),
            requested: watch::Sender::default(),
            added: Notify::new(),
            was_offline: AtomicBool::new(false),
            tell: TELL,
        }
    }

    /// Sets the least time between two calls of `news` during a refresh, which is `TELL` otherwise.
    pub fn telling_every(self, tell: Duration) -> Refresher {
        Refresher { tell, ..self }
    }

    /// Whether the last refresh found this computer offline.
    pub fn was_offline(&self) -> bool {
        self.was_offline.load(Ordering::Relaxed)
    }

    /// Refreshes feeds, and closes the day as soon as those that worked the last time had their first
    /// turn. Without a network the day stays open: nothing new could come. It ends when each had one. One that works is asked again when it is due again before the
    /// others are through. A feed that fails keeps its error for the list of feeds. `day` gives the
    /// local day of the moment when the refresh begins. `news` is called now and then
    /// (see `telling_every`) while articles arrive or new feeds are checked, and not at the end: the
    /// caller tells the UI once more then, unless the answer is false, because no feed was asked.
    pub async fn refresh(
        &self,
        which: Which,
        day: impl Fn(Timestamp) -> Date,
        news: impl Fn(),
    ) -> Result<bool, StoreError> {
        let asked = Instant::now();
        let run = Run { which, asked };
        let _requested = run.clicked().map(|at| self.request(at));
        if self.asks.try_lock().is_err() {
            self.added.notify_one();
        }
        let mut teller = Teller {
            news,
            is_news: false,
            next: asked + self.tell,
            tell: self.tell,
        };
        let mut closed = None;
        // Until one feed is reached, this computer may be offline.
        let mut is_online = false;
        let mut unreached = HashMap::new();
        // Whether feeds waited for the network before this refresh asked any.
        let mut waited = None;
        let mut asks = self.turn(run).await;
        let today = day(Timestamp::now());
        // It only helps after the clock was wrong, so the refresh goes on without it.
        let _ = blocking(|| self.store.hasten_all());
        let (mut left, mut asking) = (Left::default(), Asking::default());
        // When `left` is made again.
        let mut stale_at = asked;
        // After an error of the database no more are started, but those under way end.
        let mut failed = None;
        loop {
            if asking.feeds.is_empty()
                && let Some(error) = failed
            {
                return Err(error);
            }
            let goes_on = failed.is_none() && run.is_next(&self.requested.borrow());
            if asking.feeds.is_empty() || goes_on && Instant::now() >= stale_at {
                match blocking(|| self.left(run, &asks, &asking)) {
                    Ok(list) => {
                        left = list;
                        waited.get_or_insert(left.has_offline);
                        let wait = left.next_due.map_or(LISTED.1, |due| {
                            let wait = due.duration_since(Timestamp::now());
                            wait.clamp(LISTED.0, LISTED.1)
                        });
                        stale_at = Instant::now() + wait.unsigned_abs();
                    }
                    Err(error) => {
                        failed = Some(error);
                        continue;
                    }
                }
            }
            if goes_on {
                self.fill(&mut left, &mut asks, &mut asking, run);
            }
            if closed.is_none() {
                let waiting = left.working.iter();
                let mut kinds = waiting.chain(asking.feeds.values().map(|feed| &feed.next));
                if kinds.all(|next| next.kind != Kind::First) {
                    // Without an answer the others decide, or the end.
                    let may_close = is_online || unreached.is_empty() && waited == Some(false);
                    closed = may_close.then(|| blocking(|| self.store.close_day(today)));
                }
            }
            if asking.feeds.is_empty() {
                if left.is_empty() {
                    break;
                }
                if !goes_on {
                    // Only with more to ask, because whoever waits may keep the turn for long.
                    drop(asks);
                    asks = self.turn(run).await;
                }
                // Another refresh may have asked some meanwhile, and a pause may have begun.
                continue;
            }
            let ended = tokio::select! {
                ended = asking.ended(&mut left, &mut asks, &mut teller) => ended,
                () = self.added.notified() => {
                    stale_at = Instant::now();
                    continue;
                }
                () = sleep_until(stale_at.into()), if goes_on => continue,
            };
            match ended {
                Ok(Some(ended)) => {
                    is_online |= ended.reached;
                    if !is_online {
                        unreached.insert(ended.feed, ended.start);
                    } else if !ended.reached {
                        // Not at the end, which may be hours away.
                        blocking(|| self.settle(ended.feed, ended.start, true, &mut asks));
                    }
                    // Not at the end, because the app may be closed before.
                    if is_online {
                        blocking(|| self.count(&mut asking.signs, &asks, Timestamp::now()));
                    }
                }
                Ok(None) => {}
                Err(error) => failed = Some(error),
            }
        }
        let is_any = asks.last.values().any(|last| last.at >= asked);
        // How many more feeds may be asked for a witness.
        let mut tries = PROBES;
        if !unreached.is_empty() {
            let now = Timestamp::now();
            is_online |= asks.reached.is_some_and(|time| is_recent(time, now, AGAIN));
            if !is_online {
                if let Some(probes) = blocking(|| self.probes(asked, &asks))? {
                    let is_at_home = blocking(|| self.store.homes())?;
                    let outside = probes.iter().filter(|next| !is_at_home(&next.feed.url));
                    tries = tries.saturating_sub(outside.count());
                    let mut before = Vec::new();
                    for next in probes {
                        let feed = next.feed.id;
                        // One that cannot be read counts as none in a refresh, too.
                        let state = blocking(|| self.store.fetch_state(feed)).unwrap_or_default();
                        before.push((feed, state));
                        self.start(next, &mut asks, &mut asking, run);
                    }
                    let mut probed = Vec::new();
                    while !asking.feeds.is_empty() {
                        let probe = asking.ended(&mut left, &mut asks, &mut teller).await?;
                        let Some(probe) = probe else { continue };
                        is_online |= probe.reached;
                        probed.push((probe.feed, probe.start));
                    }
                    if is_online {
                        // Like a witness, they were asked only for others, and it was not the network.
                        for (feed, state) in before {
                            asking.signs.remove(&feed);
                            blocking(|| take_back(feed, state, &self.store));
                        }
                    } else {
                        unreached.extend(probed);
                    }
                } else {
                    // Otherwise a dead feed would be asked every 5 minutes until a pause ends.
                    is_online = !blocking(|| self.failed_together(&unreached))?;
                }
            }
            blocking(|| {
                for (&feed, &start) in &unreached {
                    self.settle(feed, start, is_online, &mut asks);
                }
            });
            if !is_online {
                let signs = &mut asking.signs;
                signs.retain(|feed, _| !unreached.contains_key(feed));
            }
        }
        blocking(|| self.count(&mut asking.signs, &asks, Timestamp::now()));
        if is_online {
            self.find_witness(tries, run, &mut left, &mut asks, &mut asking, &mut teller)
                .await?;
        }
        let is_offline = !is_online && !unreached.is_empty();
        self.was_offline.store(is_offline, Ordering::Relaxed);
        if closed.is_none() && is_online {
            closed = Some(blocking(|| self.store.close_day(today)));
        }
        closed.unwrap_or(Ok(()))?;
        Ok(is_any)
    }

    /// Counts this day for each feed that failed, but only while a feed on another host worked in the
    /// last hour. Without a network, or behind the login page of a hotel, none does. One at home is no
    /// witness, because it works without the network outside. Those without a witness stay in `signs`.
    fn count(&self, signs: &mut HashMap<Uuid, (Host, Sign)>, asks: &Asks, now: Timestamp) {
        if signs.is_empty() {
            return;
        }
        let Ok(is_at_home) = self.store.homes() else {
            return;
        };
        let worked = asks.worked.iter();
        let witnesses =
            worked.filter(|(_, (url, time))| is_recent(*time, now, WITNESS) && !is_at_home(url));
        // One of two is always on another host.
        let witnesses: Vec<_> = witnesses.map(|(host, _)| host).take(2).collect();
        signs.retain(|feed, (host, sign)| {
            let has_witness = witnesses.iter().any(|witness| *witness != host);
            if has_witness {
                // Another day will count, if this one cannot be saved.
                let _ = self.store.count_failure(*feed, *sign, now);
            }
            !has_witness
        });
    }

    /// Asks up to `tries` feeds that worked before, one after the other, while a failure would add a day and
    /// has no witness. Otherwise a dead feed that is never due together with another one would never stop.
    async fn find_witness(
        &self,
        tries: usize,
        run: Run,
        left: &mut Left,
        asks: &mut Asks,
        asking: &mut Asking,
        teller: &mut Teller<impl Fn()>,
    ) -> Result<(), StoreError> {
        for _ in 0..tries {
            // Whoever waits for the turn asks others, which may be witnesses.
            if !run.is_next(&self.requested.borrow()) {
                break;
            }
            let Some(next) = blocking(|| self.witness(run.asked, asks, &asking.signs))? else {
                break;
            };
            self.start(next, asks, asking, run);
            asking.ended(left, asks, teller).await?;
            blocking(|| self.count(&mut asking.signs, asks, Timestamp::now()));
        }
        Ok(())
    }

    /// A feed to ask for one of these that failed: the one that was asked longest ago, so that it is not
    /// always the same.
    fn witness(
        &self,
        asked: Instant,
        asks: &Asks,
        signs: &HashMap<Uuid, (Host, Sign)>,
    ) -> Result<Option<Next>, StoreError> {
        let now = Timestamp::now();
        let mut hosts = HashSet::new();
        for (feed, (host, sign)) in signs {
            if !hosts.contains(host) && self.store.would_count(*feed, *sign, now)? {
                hosts.insert(host);
            }
            // One of two is always on another host.
            if hosts.len() == 2 {
                break;
            }
        }
        if hosts.is_empty() {
            return Ok(None);
        }
        let is_at_home = self.store.homes()?;
        let others = self.spare(asked, asks)?.filter(|(feed, state)| {
            let is_other = |host: Host| hosts.iter().any(|dead| **dead != host);
            has_worked(state)
                && is_other(Host::of(&feed.url))
                && !is_at_home(&feed.url)
                && self.is_free(feed, state, now, None)
        });
        let last = |(feed, _): &(Feed, _)| asks.last.get(&feed.id).map(|last| last.at);
        Ok(others
            .min_by_key(last)
            .map(|feed| Next::again(feed, Errand::Witness)))
    }

    /// Plans the next try soon for a feed that was not reached, if the network may be the reason.
    fn settle(&self, feed: Uuid, start: Instant, is_online: bool, asks: &mut Asks) {
        // Another refresh may have asked again meanwhile, and knows better.
        let last = asks.last.get_mut(&feed).filter(|last| last.at <= start);
        let Some(last) = last else { return };
        let is_soon = match is_online {
            true => retry_soon(feed, &mut asks.failed, &self.store),
            false => forgive_failure(feed, &self.store).map(|()| true),
        };
        // A feed that was removed meanwhile has no state to mend.
        if is_soon.unwrap_or_default() {
            last.time = None;
        }
    }

    fn request(&self, at: Instant) -> Requested<'_> {
        self.requested.send_modify(|requested| requested.push(at));
        Requested {
            refresher: self,
            at,
        }
    }

    /// The turn to ask. A refresh that the user asked for later goes first until it ends: it asks all
    /// that this one would.
    async fn turn(&self, run: Run) -> MutexGuard<'_, Asks> {
        let mut requested = self.requested.subscribe();
        loop {
            // It fails only without a sender, which is here.
            let _ = requested.wait_for(|requested| run.is_next(requested)).await;
            let asks = self.asks.lock().await;
            if run.is_next(&self.requested.borrow()) {
                return asks;
            }
        }
    }

    /// Lets as many feeds stand in line as may.
    fn fill(&self, left: &mut Left, asks: &mut Asks, asking: &mut Asking, run: Run) {
        for kind in [Kind::First, Kind::Unsure] {
            while !asking.is_full(kind)
                && let Some(next) = self.pick(left.of(kind), asking, run)
            {
                self.start(next, asks, asking, run);
            }
        }
    }

    /// What is left to ask, without what is under way.
    fn left(&self, run: Run, asks: &Asks, asking: &Asking) -> Result<Left, StoreError> {
        let now = Timestamp::now();
        let under_way = asking.feeds.values().map(|feed| feed.next.feed.id);
        let under_way: HashSet<_> = under_way.collect();
        let (mut left, mut again) = (Left::default(), VecDeque::new());
        for (feed, state) in self.states()? {
            left.has_offline |= state.failures == 0 && is_unreached(state.last_error);
            if under_way.contains(&feed.id) || !self.is_free(&feed, &state, now, run.clicked()) {
                continue;
            }
            let (is_due, has_worked) = (is_due(&state, now), has_worked(&state));
            if !is_due && has_worked {
                left.next_due = left.next_due.into_iter().chain(state.next_at).min();
            }
            if !is_due && (run.which == Which::Due || state.stopped_at.is_some()) {
                continue;
            }
            let last = asks.last.get(&feed.id);
            let Some(kind) = open(run, last, now, has_worked, is_due) else {
                continue;
            };
            let next = Next {
                feed,
                kind,
                errand: Errand::Turn,
                is_unchecked: state.next_at.is_none(),
            };
            match kind {
                Kind::Again => again.push_back(next),
                Kind::First | Kind::Unsure => left.of(kind).push_back(next),
            }
        }
        // When all had a turn, the next refresh has these. Otherwise slow feeds could be asked again
        // and again.
        if !left.is_empty() {
            left.working.append(&mut again);
        }
        Ok(left)
    }

    /// Takes the first feed whose host has room, and leaves out those whose host wants a pause.
    fn pick(&self, left: &mut VecDeque<Next>, asking: &Asking, run: Run) -> Option<Next> {
        let mut at = 0;
        while let Some(Next { feed, .. }) = left.get(at) {
            let host = Host::of(&feed.url);
            let same = asking.feeds.values().filter(|other| other.host == host);
            let count = same.count();
            if count < FROM_HOST {
                if self.pace.is_paused(&feed.url, run.clicked()) {
                    left.remove(at);
                    continue;
                }
                // Of a host that wants a pause, a click asks one, to see whether it still does.
                if count == 0 || !self.pace.is_paused(&feed.url, None) {
                    return left.remove(at);
                }
            }
            at += 1;
        }
        None
    }

    /// The feeds without an error that this refresh, which began at `asked`, has not asked.
    fn spare(
        &self,
        asked: Instant,
        asks: &Asks,
    ) -> Result<impl Iterator<Item = (Feed, FetchState)>, StoreError> {
        let states = self.states()?;
        Ok(states.filter(move |(feed, state)| {
            asks.is_left(feed.id, asked) && state.last_error.is_none()
        }))
    }

    /// Some feeds that worked and are not due. `None` when there are such feeds, but nobody may be
    /// asked, because each wants a pause.
    fn probes(&self, asked: Instant, asks: &Asks) -> Result<Option<Vec<Next>>, StoreError> {
        let now = Timestamp::now();
        let mut worked = self.spare(asked, asks)?.peekable();
        let is_any = worked.peek().is_some();
        let free = worked.filter(|(feed, state)| self.is_free(feed, state, now, None));
        let probes = free
            .take(PROBES)
            .map(|feed| Next::again(feed, Errand::Probe));
        let probes: Vec<_> = probes.collect();
        Ok((!is_any || !probes.is_empty()).then_some(probes))
    }

    /// Whether feeds on several hosts that had worked cannot be reached now: rather this computer is
    /// offline than all of them. `unreached` are those of this refresh. The failures of others were
    /// taken back a few minutes ago, for the same reason.
    fn failed_together(&self, unreached: &HashMap<Uuid, Instant>) -> Result<bool, StoreError> {
        let failed = self.states()?.filter(|(feed, state)| {
            let is_new = unreached.contains_key(&feed.id);
            let before = FetchState {
                failures: state.failures.saturating_sub(u32::from(is_new)),
                ..state.clone()
            };
            has_worked(&before) && is_unreached(before.last_error)
        });
        let hosts: HashSet<_> = failed.map(|(feed, _)| Host::of(&feed.url)).collect();
        Ok(hosts.len() > 1)
    }

    /// Each feed that is followed, with its state.
    fn states(&self) -> Result<impl Iterator<Item = (Feed, FetchState)>, StoreError> {
        Ok(self.store.feeds()?.into_iter().map(|feed| {
            // A state that cannot be read must not keep a feed from being asked.
            let state = self.store.fetch_state(feed.id).unwrap_or_default();
            (feed, state)
        }))
    }

    /// Whether a feed wants no pause, and its host wants none: see `Pace::is_paused`.
    fn is_free(
        &self,
        feed: &Feed,
        state: &FetchState,
        now: Timestamp,
        clicked: Option<Instant>,
    ) -> bool {
        !is_paused(state, now) && !self.pace.is_paused(&feed.url, clicked)
    }

    /// Lets a feed stand in line, and asks it when it has its turn. One that is due leaves the line when
    /// somebody else goes before its refresh.
    fn start(&self, next: Next, asks: &mut Asks, asking: &mut Asking, run: Run) {
        let (feed, errand) = (next.feed.id, next.errand);
        let asked = Asked {
            at: Instant::now(),
            time: Some(Timestamp::now()),
        };
        let (store, fetcher) = (self.store.clone(), self.fetcher.clone());
        let (sources, pace) = (self.sources.clone(), self.pace.clone());
        // Here, because tasks begin in any order. A source that panics stops no other feed.
        let later = if next.kind == Kind::Unsure { LATER } else { 0 };
        let line_up = AssertUnwindSafe(|| {
            let url = &next.feed.url;
            pace.line_up(url, sources.of(url), later)
        });
        let Ok(place) = catch_unwind(line_up) else {
            asks.last.insert(feed, asked);
            return;
        };
        let mut requested = self.requested.subscribe();
        let task = asking.tasks.spawn(async move {
            let turn = tokio::select! {
                biased;
                _ = requested.wait_for(|requested| !run.is_next(requested)), if errand == Errand::Turn => {
                    return Outcome::NotAsked;
                }
                turn = pace.start(place) => turn,
            };
            // The list is from before the wait.
            match store.follows(feed) {
                Ok(true) => {}
                Ok(false) => return Outcome::Removed,
                Err(error) => return Outcome::Failed(error),
            }
            let asker = Asker {
                in_refresh: true,
                clicked: run.clicked(),
                errand,
                ..Asker::new(&fetcher, &sources, &pace, &store)
            };
            // The store keeps the error.
            match asker.refresh(feed, turn).await.transpose() {
                Some(refreshed) => Outcome::Asked(refreshed),
                None => Outcome::NotAsked,
            }
        });
        let under_way = UnderWay {
            host: Host::of(&next.feed.url),
            next,
            asked,
        };
        asking.feeds.insert(task.id(), under_way);
    }

    /// The turn to refresh, or `None` while feeds are asked. Adding a feed that is already there holds
    /// it.
    pub fn try_start(&self) -> Option<impl Drop + '_> {
        self.asks.try_lock().ok()
    }

    /// Waits for the feeds that are asked, and keeps others from starting while the result lives. The
    /// restart of an update holds it.
    pub async fn wait(&self) -> impl Drop + '_ {
        let _requested = self.request(Instant::now());
        self.asks.lock().await
    }

    /// Subscribes to the feed behind a link. `allowed` is the host and port on a private network that
    /// the user confirmed for it, which only a feed on that host gets. A feed that is there is not
    /// asked while a refresh asks others or its server wants a pause.
    pub async fn subscribe(
        &self,
        link: &Url,
        allowed: Option<(String, u16)>,
    ) -> Result<Uuid, PipelineError> {
        let asker = Asker::new(&self.fetcher, &self.sources, &self.pace, &self.store);
        let subscriber = Subscriber::new(asker, allowed, Some(&self.asks));
        subscriber.subscribe(link).await
    }
}

/// Whether a refresh may ask a feed, and why. One that works is open again when it is due: a refresh
/// with many dead feeds takes hours, and those that work must not wait for its end.
fn open(
    run: Run,
    last: Option<&Asked>,
    now: Timestamp,
    has_worked: bool,
    is_due: bool,
) -> Option<Kind> {
    let was_recent = last
        .and_then(|last| last.time)
        .is_some_and(|time| is_recent(time, now, AGAIN));
    let first = if has_worked {
        Kind::First
    } else {
        Kind::Unsure
    };
    match last.is_none_or(|last| last.at < run.asked) {
        true => (run.which == Which::All || !was_recent).then_some(first),
        false => (has_worked && is_due && !was_recent).then_some(Kind::Again),
    }
}

/// Whether less than this has passed. A time in the future is from a clock that was wrong.
fn is_recent(time: Timestamp, now: Timestamp, limit: Duration) -> bool {
    let age = now.duration_since(time);
    !age.is_negative() && age.unsigned_abs() < limit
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
    let link = s.feed(feed)?.ok_or(StoreError::NotFound)?.url;
    let turn = asker.turn(sources.of(&link), &link).await;
    // Nothing else asks here, so no host wants a pause.
    Ok(asker.refresh(feed, turn).await?.unwrap_or_default())
}

impl Asker<'_> {
    /// Asks in this turn. `None` when its host wants a pause, so that it was not asked.
    pub(super) async fn refresh(
        &self,
        feed: Uuid,
        turn: Turn<'_>,
    ) -> Result<Option<Refresh>, PipelineError> {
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
        let is_stopped = state.stopped_at.is_some();
        // A new owner of the address could say that nothing changed, and send anything the next day.
        let known = |value: &Option<String>| value.clone().filter(|_| !is_stopped);
        let request = Request {
            etag: known(&state.etag),
            last_modified: known(&state.last_modified),
            ..source.plan(&link)
        };
        let Some((answer, turn)) = asker.ask_unless_paused(turn, request).await else {
            return Ok(None);
        };
        let asked = answer.as_ref().ok().and_then(|answer| answer.retry_after);
        let refreshed = match answer {
            Ok(answer) if answer.status == 304 && !is_stopped => {
                blocking(|| unchanged(feed, &state, &answer, s)).map_err(PipelineError::from)
            }
            Ok(answer) => asker.read_and_save(feed, &link, &state, answer, turn).await,
            Err(error) => Err(error.into()),
        };
        let reached = was_reached(&refreshed);
        if let Err(error) = &refreshed {
            if self.errand.may_fail(reached) {
                s.fail_fetch(feed, &state, |now| failed(now, error, asked))?;
            } else if asked.is_some() {
                let paused_until = pause_until(asked);
                s.change_fetch(feed, |state| {
                    Some(FetchState {
                        paused_until,
                        ..state
                    })
                })?;
            }
        }
        refreshed.map(Some)
    }

    async fn read_and_save(
        &self,
        feed: Uuid,
        link: &Url,
        started: &FetchState,
        answer: Response,
        mut turn: Turn<'_>,
    ) -> Result<Refresh, PipelineError> {
        let answer = Arc::new(successful(answer)?);
        let parsed = self.read(link, &answer, &mut turn).await?;
        self.check_known(feed, started, &parsed)?;
        // Without more to ask, the place in the refresh is held until all is saved.
        let (parsed, _turn) = self.add_more(link, parsed, turn).await;
        let settled = blocking(|| self.store.settle_address(feed, &answer.final_url))?;
        if settled == feed {
            return save_feed(feed, started, parsed, &answer, self.store);
        }
        // That one may have stopped. By now it has the entries of both. When the user has just followed the
        // address that leads there, that is the answer already. One that never worked and stopped itself got
        // the question above.
        if started.interval.is_none() {
            blocking(|| self.store.follow_again(settled, parsed.site.as_ref()))?;
        }
        let started = self.store.fetch_state(settled)?;
        if let Err(error) = self.check_known(settled, &started, &parsed) {
            let end = |now| failed(now, &error, None);
            self.store.fail_fetch(settled, &started, end)?;
            return Err(error);
        }
        save_feed(settled, &started, parsed, &answer, self.store)
    }

    /// An error for a stopped feed whose answer has nothing that is known from before: somebody else may
    /// have its address now. When the user takes that one too, the store notes it.
    fn check_known(
        &self,
        feed: Uuid,
        started: &FetchState,
        parsed: &ParsedFeed,
    ) -> Result<(), PipelineError> {
        if started.stopped_at.is_none() {
            return Ok(());
        }
        let is_accepted = self.errand == (Errand::Retry { accept: true });
        let entries = parsed.items.iter();
        let entries = entries.map(|item| Traits {
            key: &item.key,
            link: item.link.as_ref(),
            title: value(&item.metadata.title).map(String::as_str),
            published: value(&item.metadata.published).map(|date| date.at),
        });
        let entries: Vec<_> = entries.collect();
        blocking(|| {
            // The user may have followed the feed again meanwhile.
            let is_stopped = self.store.fetch_state(feed)?.stopped_at.is_some();
            if !is_stopped || self.store.knows_any(feed, &entries)? {
                return Ok(());
            }
            match is_accepted {
                true => Ok(self.store.note_new_owner(feed, parsed.site.as_ref())?),
                false => Err(PipelineError::OtherFeed),
            }
        })
    }
}

/// The server says that nothing changed since the last answer.
fn unchanged(
    feed: Uuid,
    started: &FetchState,
    answer: &Response,
    s: &Store,
) -> Result<Refresh, StoreError> {
    let settled = s.settle_address(feed, &answer.final_url)?;
    if settled == feed {
        let wait = s.interval_in_use(feed, started.interval)?;
        let state = worked(started.clone(), wait, answer.retry_after);
        s.finish_fetch(feed, started, state)?;
    } else {
        // Another feed that has this address goes on by itself. One that stopped is asked at once instead
        // of in a month, because its address has just answered.
        s.change_fetch(settled, |state| {
            state.stopped_at?;
            Some(FetchState {
                next_at: None,
                ..state
            })
        })?;
    }
    Ok(Refresh::default())
}

/// Whether it is time to fetch a feed again.
pub fn is_due(state: &FetchState, now: Timestamp) -> bool {
    has_come(state.next_at, now, longest_wait(state))
}

/// Whether the server of a feed asked for a pause that has not ended. Then nobody may fetch it.
pub fn is_paused(state: &FetchState, now: Timestamp) -> bool {
    !has_come(state.paused_until, now, MAX_WAIT)
}

/// Whether a refresh got any answer from the feed's server. Without one, either the server or this
/// computer is offline.
pub fn was_reached(refreshed: &Result<Refresh, PipelineError>) -> bool {
    let unreached = [FetchError::Network, FetchError::Timeout];
    !matches!(refreshed, Err(PipelineError::Fetch(error)) if unreached.contains(error))
}

/// The same for the error that is kept of a feed.
fn is_unreached(error: Option<FeedError>) -> bool {
    matches!(error, Some(FeedError::Network | FeedError::Timeout))
}

/// Takes back the failure that `refresh` has just stored for a feed that was not reached, because no
/// other feed was either: this computer is offline. The error stays, and the feed is due again soon.
pub fn forgive_failure(feed: Uuid, s: &Store) -> Result<(), StoreError> {
    s.change_fetch(feed, |mut state| {
        // Without an error the user has followed it again since then.
        state.last_error?;
        forget_try(&mut state, Timestamp::now());
        Some(FetchState {
            failures: state.failures.saturating_sub(1),
            next_at: Some(after(OFFLINE_WAIT, MAX_WAIT)),
            ..state
        })
    })?;
    Ok(())
}

/// Gives a feed the state from before a failure that `refresh` has just stored for it, unless something else
/// changed it since then.
fn take_back(feed: Uuid, before: FetchState, s: &Store) {
    // If it cannot be saved, the feed shows an error until it is asked again.
    let _ = s.change_fetch(feed, |now| {
        let is_ours = now.failures == before.failures + 1 && is_unreached(now.last_error);
        is_ours.then_some(before)
    });
}

/// Plans the next try soon for a feed that worked before and failed for the first time, because the
/// network may not have been back when it was asked. The failure counts, and `failed` keeps its time.
/// Others count as the same one for 5 minutes: after sleep a feed is asked every 10 seconds, and must
/// not wait for hours because the network took a minute. A server that is down gains no more than the
/// tries of those 5 minutes. Tells whether it planned one.
fn retry_soon(
    feed: Uuid,
    failed: &mut HashMap<Uuid, Timestamp>,
    s: &Store,
) -> Result<bool, StoreError> {
    let now = Timestamp::now();
    s.change_fetch(feed, |state| {
        let is_first = state.failures == 1;
        let first = failed.get(&feed);
        let is_same =
            state.failures == 2 && first.is_some_and(|first| is_recent(*first, now, OFFLINE_WAIT));
        let has_worked = state.interval.is_some() && state.stopped_at.is_none();
        if !has_worked || !is_first && !is_same {
            return None;
        }
        if is_first {
            failed.insert(feed, now);
        }
        Some(FetchState {
            failures: 1,
            next_at: Some(after(OFFLINE_WAIT, MAX_WAIT)),
            ..state
        })
    })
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
    let origin = site_of(&response.final_url);
    let dates = parsed.items.iter();
    let dates = dates.filter_map(|item| date_of(&item.metadata));
    let measured = automatic(dates, Timestamp::now());
    // A feed that is empty for a day, as some are at weekends, still posts as often as before.
    let measured = measured.or(started.interval).unwrap_or(NOT_MEASURED);
    blocking(|| {
        // First, so that no page is fetched in between.
        s.set_no_pages(feed, parsed.no_pages)?;
        s.fill_feed(feed, &parsed.title, parsed.site.as_ref())?;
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
            audio: item.audio,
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
        s.set_offered_picture(feed, parsed.picture.as_ref())?;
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

/// The end of the pause that a server asked for.
fn pause_until(asked: Option<Duration>) -> Option<Timestamp> {
    asked.map(|pause| after(pause, MAX_WAIT))
}

/// The state after a fetch that worked. `wait` is the interval in use, and `asked` the pause that the
/// server asked for.
fn worked(state: FetchState, wait: Duration, asked: Option<Duration>) -> FetchState {
    FetchState {
        last_error: None,
        failures: 0,
        failing: Failing::default(),
        stopped_at: None,
        next_at: Some(after(wait.max(asked.unwrap_or_default()), MAX_WAIT)),
        paused_until: pause_until(asked),
        ..state
    }
}

/// The state after a fetch that failed: how often in a row, why, and when to try again. That is in 30
/// minutes, doubled for each failure after the first, or later when the feed is stopped: see `next_try`. A
/// server can ask for more. The days on which it failed are counted elsewhere: see `Refresher::count`.
fn failed(mut state: FetchState, error: &PipelineError, asked: Option<Duration>) -> FetchState {
    let doublings = state.failures.min(10);
    let wait = match state.stopped_at {
        Some(_) => next_try(&mut state, error, Timestamp::now()),
        None => FAILURE_WAIT * 2_u32.pow(doublings),
    };
    FetchState {
        failures: state.failures.saturating_add(1),
        last_error: Some(reason(&state, error)),
        next_at: Some(after(
            wait.max(asked.unwrap_or_default()),
            longest_wait(&state),
        )),
        paused_until: pause_until(asked),
        ..state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test::refresher;

    #[test]
    fn a_long_refresh_asks_a_feed_again_when_it_is_due_again() {
        let (asked, now) = (Instant::now(), Timestamp::now());
        let later = |minutes: u64| asked + Duration::from_secs(60 * minutes);
        let last = |at: Instant, minutes: i64| Asked {
            at,
            time: Some(now - SignedDuration::from_mins(minutes)),
        };
        for which in [Which::Due, Which::All] {
            let run = Run {
                which,
                asked: later(1),
            };
            let open =
                |last: Option<Asked>, has_worked| open(run, last.as_ref(), now, has_worked, true);
            // Not asked yet by this refresh.
            assert_eq!(open(None, false), Some(Kind::Unsure));
            assert_eq!(open(Some(last(asked, 15)), false), Some(Kind::Unsure));
            // Only the user may ask again so soon, but the clock may have been ahead.
            let recent = (which == Which::All).then_some(Kind::First);
            assert_eq!(open(Some(last(asked, 14)), true), recent);
            assert_eq!(open(Some(last(asked, -60)), true), Some(Kind::First));
            // A feed that fails is asked once.
            assert_eq!(open(Some(last(later(2), 90)), false), None);
            assert_eq!(open(Some(last(later(2), 15)), true), Some(Kind::Again));
            // Also when its state could not be saved, and it still looks due.
            assert_eq!(open(Some(last(later(2), 14)), true), None);
        }
    }

    #[test]
    fn news_come_3_seconds_apart_if_nothing_else_is_said() {
        let (refresher, folder) = refresher([].into());
        assert_eq!(refresher.tell, Duration::from_secs(3));
        drop(refresher);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Or a server that is down would be asked again and again after each sleep.
    #[test]
    fn failures_count_as_one_for_5_minutes_after_the_first() {
        let (refresher, folder) = refresher([].into());
        let store = refresher.store.clone();
        let feed = store.add_feed(&"https://a.example/".parse().unwrap(), "", None);
        let feed = feed.unwrap();
        // The last is from before the clock was set back.
        for (ago, is_same) in [
            (0, true),
            (290, true),
            (300, false),
            (86_400, false),
            (-60, false),
        ] {
            let failed_again = FetchState {
                failures: 2,
                interval: Some(NOT_MEASURED),
                ..FetchState::default()
            };
            store.set_fetch_state(feed, &failed_again).unwrap();
            let first = Timestamp::now() - SignedDuration::from_secs(ago);
            let mut failed = HashMap::from([(feed, first)]);
            assert_eq!(retry_soon(feed, &mut failed, &store).unwrap(), is_same);
            let failures = store.fetch_state(feed).unwrap().failures;
            assert_eq!(failures, if is_same { 1 } else { 2 }, "{ago}");
            assert_eq!(failed[&feed], first, "the time does not move on");
        }
        drop((refresher, store));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Somebody else can change it while the other probes are asked.
    #[test]
    fn only_the_failure_of_a_probe_is_taken_back() {
        let (refresher, folder) = refresher([].into());
        let store = refresher.store.clone();
        let feed = store.add_feed(&"https://a.example/".parse().unwrap(), "", None);
        let feed = feed.unwrap();
        let before = FetchState {
            etag: Some("one".into()),
            ..FetchState::default()
        };
        let failed = |failures: u32, error: FeedError| FetchState {
            failures,
            last_error: Some(error),
            ..before.clone()
        };
        for (now, is_ours) in [
            (failed(1, FeedError::Timeout), true),
            (failed(2, FeedError::Timeout), false),
            (failed(1, FeedError::Gone), false),
            // Followed again, or asked with success.
            (FetchState::default(), false),
        ] {
            store.set_fetch_state(feed, &now).unwrap();
            take_back(feed, before.clone(), &store);
            let expected = if is_ours { &before } else { &now };
            assert_eq!(store.fetch_state(feed).unwrap(), *expected);
        }
        drop((refresher, store));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_feed_is_a_witness_for_an_hour() {
        let (refresher, folder) = refresher([].into());
        let store = refresher.store.clone();
        let link = |name: &str| -> Url { format!("https://{name}.example/").parse().unwrap() };
        let (dead, now) = (link("dead"), Timestamp::now());
        let feed = store.add_feed(&dead, "", None).unwrap();
        let failed = FetchState {
            failures: 1,
            last_error: Some(FeedError::NotFound),
            ..FetchState::default()
        };
        // The last is from before the clock was set back.
        for (name, minutes, days) in [
            ("other", 59, 1),
            ("other", 60, 0),
            ("other", 9 * 60, 0),
            ("other", -5, 0),
            ("dead", 1, 0),
        ] {
            store.set_fetch_state(feed, &failed).unwrap();
            let time = now - SignedDuration::from_mins(minutes);
            let worked = HashMap::from([(Host::of(&link(name)), (link(name), time))]);
            let asks = Asks {
                worked,
                ..Asks::default()
            };
            let mut signs = HashMap::from([(feed, (Host::of(&dead), Sign::Failed))]);
            refresher.count(&mut signs, &asks, now);
            let state = store.fetch_state(feed).unwrap();
            assert_eq!(state.failing.days, days, "{name} {minutes}");
        }
        drop((refresher, store));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn the_witness_is_the_feed_that_was_asked_longest_ago() {
        let (refresher, folder) = refresher([].into());
        let store = refresher.store.clone();
        let add = |link: &str, state: FetchState| {
            let link: Url = link.parse().unwrap();
            let feed = store.add_feed(&link, "", None).unwrap();
            store.set_fetch_state(feed, &state).unwrap();
            (feed, link)
        };
        let good = FetchState {
            next_at: Some(after(OFFLINE_WAIT, MAX_WAIT)),
            interval: Some(NOT_MEASURED),
            ..FetchState::default()
        };
        let failed = FetchState {
            failures: 1,
            last_error: Some(FeedError::NotFound),
            ..good.clone()
        };
        let paused = FetchState {
            paused_until: good.next_at,
            ..good.clone()
        };
        let new = FetchState::default();
        let (dead, link) = add("https://dead.example/", failed.clone());
        // None of these may be asked.
        add("https://dead.example/other", good.clone());
        add("http://192.168.0.7/feed", good.clone());
        add("https://paused.example/", paused);
        add("https://failed.example/", failed);
        add("https://new.example/", new);
        let (_, wants_pause) = add("https://busy.example/", good.clone());
        refresher.pace.pause(&wants_pause, OFFLINE_WAIT);
        let (a, _) = add("https://a.example/", good.clone());
        let (b, _) = add("https://b.example/", good.clone());
        let (c, _) = add("https://c.example/", good);

        let start = Instant::now();
        let later = |seconds| start + Duration::from_secs(seconds);
        let mut asks = Asks::default();
        let mut ask = |feed, at| {
            asks.last.insert(feed, Asked { at, time: None });
            let signs = HashMap::from([(dead, (Host::of(&link), Sign::Failed))]);
            let next = refresher.witness(later(100), &asks, &signs).unwrap();
            next.map(|next| next.feed.id)
        };
        assert_eq!(ask(a, later(30)), Some(b), "never asked");
        assert_eq!(ask(b, later(10)), Some(c));
        assert_eq!(ask(c, later(20)), Some(b));
        // By this refresh.
        assert_eq!(ask(b, later(101)), Some(c));
        assert_eq!(ask(c, later(102)), Some(a));
        assert_eq!(ask(a, later(103)), None);
        drop((refresher, store));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The computer slept for a while, and has no network when it wakes up. Each request fails here before
    /// anything is sent.
    #[tokio::test]
    async fn a_witness_from_before_does_not_count_a_failure_without_a_network() {
        let (refresher, folder) = refresher([].into());
        let fetcher = Fetcher::new([].into()).https_only(Duration::ZERO);
        let refresher = Refresher {
            fetcher: Arc::new(fetcher),
            ..refresher
        };
        let store = refresher.store.clone();
        let feed = store.add_feed(&"https://a.example/".parse().unwrap(), "", None);
        let feed = feed.unwrap();
        let other: Url = "https://b.example/".parse().unwrap();
        let time = Timestamp::now() - SignedDuration::from_mins(40);
        let worked = HashMap::from([(Host::of(&other), (other, time))]);
        refresher.asks.lock().await.worked = worked;
        let day = |_| jiff::civil::date(2026, 12, 28);
        assert!(refresher.refresh(Which::Due, day, || ()).await.unwrap());
        let state = store.fetch_state(feed).unwrap();
        assert!(is_unreached(state.last_error), "{:?}", state.last_error);
        assert_eq!(state.failing, Failing::default());
        drop((refresher, store));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// No task begins, because the test never waits, so nothing is asked.
    #[tokio::test]
    async fn a_line_is_50_feeds_that_work_and_36_others_and_2_of_a_host() {
        let (refresher, folder) = refresher([].into());
        let feeds = |kind, count: usize, on_host: usize| {
            let feed = move |n| Next {
                feed: Feed {
                    id: Uuid::now_v7(),
                    url: format!("https://{kind:?}-{}.example/{n}", n / on_host)
                        .parse()
                        .unwrap(),
                    title: String::new(),
                },
                kind,
                errand: Errand::Turn,
                is_unchecked: false,
            };
            (0..count).map(feed).collect::<VecDeque<_>>()
        };
        let run = Run {
            which: Which::Due,
            asked: Instant::now(),
        };
        // So many that work go before one of the others at most: those in line, and those that come later.
        assert_eq!(UNDER_WAY.0 as u64 + LATER, 250);
        // How many work, how many of those are on a host, and how many of each kind then stand in line.
        for (working, on_host, expected) in
            [(40, 1, (40, 36)), (90, 1, (50, 36)), (90, 45, (4, 36))]
        {
            let mut left = Left {
                working: feeds(Kind::First, working, on_host),
                unsure: feeds(Kind::Unsure, 60, 1),
                next_due: None,
                has_offline: false,
            };
            let (mut asks, mut asking) = (Asks::default(), Asking::default());
            refresher.fill(&mut left, &mut asks, &mut asking, run);
            let count = asking.feeds.len();
            let kinds = asking.feeds.values().map(|feed| feed.next.kind);
            let unsure = kinds.filter(|kind| *kind == Kind::Unsure).count();
            assert_eq!((count - unsure, unsure), expected, "{working}");
        }
        drop(refresher);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Slow feeds that are due again before all had a turn: the refresh still gets to the others, and
    /// ends.
    #[test]
    fn feeds_that_are_due_again_keep_no_refresh_from_ending() {
        let (refresher, folder) = refresher([].into());
        let store = refresher.store.clone();
        let add = |link: &str| store.add_feed(&link.parse().unwrap(), "", None).unwrap();
        let (slow, new) = (add("https://slow.example/"), add("https://new.example/"));
        let now = Timestamp::now();
        let works = FetchState {
            next_at: Some(now),
            interval: Some(NOT_MEASURED),
            ..FetchState::default()
        };
        store.set_fetch_state(slow, &works).unwrap();
        let asked = Instant::now();
        let mut asks = Asks::default();
        for which in [Which::Due, Which::All] {
            asks.last.clear();
            let next = |asks: &Asks| {
                let left = refresher.left(Run { which, asked }, asks, &Asking::default());
                let left = left.unwrap();
                let feeds = left.working.iter().chain(&left.unsure);
                feeds.map(|next| next.feed.id).collect::<Vec<_>>()
            };
            assert_eq!(next(&asks), [slow, new]);
            let time = Some(now - AGAIN);
            asks.last.insert(slow, Asked { at: asked, time });
            assert_eq!(next(&asks), [slow, new], "due again");
            asks.last.insert(new, Asked { at: asked, time });
            assert!(next(&asks).is_empty(), "each had a turn");
        }
        drop(refresher);
        drop(store);
        let _ = std::fs::remove_dir_all(folder);
    }
}
