//! Whose turn it is to ask a host or a source.

use std::collections::HashMap;
use std::ops::Deref;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard, Notify};
use tokio::time::{Instant, sleep, sleep_until};
use url::Url;

use super::{MAX_WAIT, after, has_come, wanted_pause};
use crate::extract::metadata::same_site;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::Source;

/// How many requests run at a time for each host.
const FOR_HOST: usize = 2;
/// How many feeds of a refresh are asked and read at a time.
const FOR_REFRESH: usize = 6;
/// From this size on, in bytes, a feed is read alone. A hostile one can take 16 times its size, and
/// ordinary feeds are smaller.
const LARGE: usize = 5_000_000;
/// How long a feed of a refresh keeps its place while its server says nothing. Then it goes on waiting
/// without one: most sites begin to answer within a second.
const PATIENCE: Duration = Duration::from_secs(3);
/// How many wait like that at a time. Each holds only a connection, and at most the 2 MB that HTTP/2
/// receives ahead, because its answer is loaded in a place again.
pub(super) const SILENT: usize = 24;

/// Keeps requests from being too many for one host, or too close for one source. The app makes one,
/// and everything that asks for feeds or pages shares it. Images take no turn: a page with many
/// pictures would be slow.
pub struct Pace {
    state: Mutex<State>,
    /// Told whenever somebody who waits may have a turn now.
    changed: Notify,
    /// Held while a large feed is read.
    large: AsyncMutex<()>,
    patience: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            state: Mutex::default(),
            changed: Notify::default(),
            large: AsyncMutex::default(),
            patience: PATIENCE,
        }
    }
}

#[derive(Default)]
struct State {
    /// How many requests run for each host. Without those that have none.
    hosts: HashMap<Host, usize>,
    /// The sources that keep a gap.
    sources: HashMap<&'static str, Asked>,
    /// How many places of the refresh are taken.
    places: usize,
    /// How many feeds gave theirs away, because their server says nothing.
    silent: usize,
    /// How many of those have an answer now, and need a place to load it. They go before all others.
    back: usize,
    /// The hosts that asked for a pause, also those whose pause has ended since the last one came.
    pauses: HashMap<Host, Pause>,
    /// When anybody outside the home network last answered.
    last_answer: Option<Timestamp>,
    /// In the order in which they came.
    waiting: Vec<(u64, Wanted)>,
    /// The number of the next one that waits.
    next: u64,
}

/// A name with its port, as two servers may share a name.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Host(String, Option<u16>);

impl Host {
    pub(crate) fn of(url: &Url) -> Host {
        let name = url.host_str().unwrap_or_default();
        Host(name.to_owned(), url.port_or_known_default())
    }
}

/// How long a host wants no automatic requests.
struct Pause {
    asked: std::time::Instant,
    /// By the clock, which goes on while the computer sleeps.
    end: Timestamp,
}

impl Pause {
    fn holds(&self, now: Timestamp) -> bool {
        !has_come(Some(self.end), now, MAX_WAIT)
    }
}

/// When a source was last asked.
#[derive(Clone, Copy)]
enum Asked {
    Now,
    /// It may be asked again from this moment on.
    Until(Instant),
}

/// What a request needs before it can run.
#[derive(Clone)]
struct Wanted {
    host: Host,
    /// A source that keeps a gap, and how long it is.
    source: Option<(&'static str, Duration)>,
    is_page: bool,
    /// Whether it needs one of the places of the refresh.
    in_refresh: bool,
    /// Whether nobody waits for it. It leaves one of the places of the host free, and goes last.
    in_background: bool,
    /// How many that come later may go first.
    later: u64,
}

impl Wanted {
    /// `source` is `None` for a page.
    fn new(url: &Url, source: Option<&dyn Source>) -> Wanted {
        Wanted {
            host: Host::of(url),
            source: source
                .map(|source| (source.id(), source.gap()))
                .filter(|(_, gap)| !gap.is_zero()),
            is_page: source.is_none(),
            in_refresh: false,
            in_background: false,
            later: 0,
        }
    }

    fn in_refresh(url: &Url, source: &dyn Source, later: u64) -> Wanted {
        Wanted {
            in_refresh: true,
            later,
            ..Wanted::new(url, Some(source))
        }
    }
}

impl State {
    fn can_start(&self, wanted: &Wanted, now: Instant) -> bool {
        let for_host = if wanted.in_background { 1 } else { FOR_HOST };
        (!wanted.in_refresh || self.places + self.back < FOR_REFRESH)
            && self.hosts.get(&wanted.host).is_none_or(|n| *n < for_host)
            && match wanted.source.and_then(|(id, _)| self.sources.get(id)) {
                None => true,
                Some(Asked::Now) => false,
                Some(Asked::Until(end)) => *end <= now,
            }
    }

    /// The one to start next: a page before a feed, then the one that came first, unless it lets
    /// later ones go first. Those that wait for something else keep nobody from starting.
    fn first(&self, now: Instant) -> Option<u64> {
        let ready = self.waiting.iter();
        let ready = ready.filter(|(_, wanted)| self.can_start(wanted, now));
        let first = ready.min_by_key(|(number, wanted)| {
            (wanted.in_background, !wanted.is_page, number + wanted.later)
        });
        first.map(|(number, _)| *number)
    }

    fn start(&mut self, wanted: &Wanted) {
        *self.hosts.entry(wanted.host.clone()).or_default() += 1;
        if let Some((id, _)) = wanted.source {
            self.sources.insert(id, Asked::Now);
        }
        self.places += usize::from(wanted.in_refresh);
    }

    /// When the gap of the source ends, if that is what this one waits for.
    fn gap_end(&self, wanted: &Wanted, now: Instant) -> Option<Instant> {
        match self.sources.get(wanted.source?.0)? {
            Asked::Until(end) if *end > now => Some(*end),
            _ => None,
        }
    }
}

/// Where a feed of a refresh is counted.
#[derive(Clone, Copy)]
enum Place {
    Taken,
    Silent,
    Back,
}

impl State {
    fn count(&mut self, place: Place) -> &mut usize {
        match place {
            Place::Taken => &mut self.places,
            Place::Silent => &mut self.silent,
            Place::Back => &mut self.back,
        }
    }

    /// Whether another one may be counted there.
    fn has_room(&self, place: Place) -> bool {
        match place {
            Place::Taken => self.places < FOR_REFRESH,
            Place::Silent => self.silent < SILENT,
            Place::Back => true,
        }
    }
}

/// Holds the host and the source until it is dropped.
#[must_use = "the turn ends when this is dropped"]
pub struct Turn<'a> {
    pace: &'a Pace,
    /// `None` once the host and the source are free again.
    asks: Option<(Host, Option<(&'static str, Duration)>)>,
    /// What it has of a refresh, or `None` outside of one.
    place: Option<Place>,
    /// Keeps other large feeds from being read. It ends with the turn: whoever waits for another turn
    /// must not hold it, because those who wait for it may have all places.
    alone: Option<AsyncMutexGuard<'a, ()>>,
}

impl Turn<'_> {
    /// Waits until no other large feed is read, if this answer is large. Until the turn ends, no other
    /// one is.
    pub(super) async fn wait_to_read(&mut self, answer: &Response) {
        if answer.body.len() > LARGE {
            self.alone = Some(self.pace.large.lock().await);
        }
    }

    /// Asks, and lets others ask the host and the source once it is known whether it wants a pause.
    /// While the server says nothing for long, others have the place in the refresh.
    pub(super) async fn ask(
        &mut self,
        f: &Fetcher,
        request: Request,
    ) -> Result<Response, FetchError> {
        let (asked, start) = (request.url.clone(), std::time::Instant::now());
        let mut begun = pin!(f.begin(request));
        let begun = tokio::select! {
            biased;
            begun = &mut begun => begun,
            () = self.lend_place(), if self.place.is_some() => begun.await,
        };
        let answer = match begun {
            Ok(begun) => {
                self.take_place_back().await;
                begun.read().await
            }
            Err(error) => Err(error),
        };
        if let Ok(answer) = &answer {
            self.pace.heard(&asked, answer, start);
            if !f.reaches_home() {
                self.pace.heard_from_outside();
            }
        }
        self.answered();
        answer
    }

    /// Gives the place in the refresh away after a while, as soon as not too many others did.
    async fn lend_place(&mut self) {
        sleep(self.pace.patience).await;
        self.move_to(Place::Silent).await;
    }

    /// Waits for a place in the refresh, if this one was given away.
    async fn take_place_back(&mut self) {
        if let Some(Place::Silent) = self.place {
            self.move_to(Place::Back).await;
            self.move_to(Place::Taken).await;
        }
    }

    /// Waits until there is room, and then changes both counts at once.
    async fn move_to(&mut self, to: Place) {
        loop {
            let mut changed = pin!(self.pace.changed.notified());
            // Before looking, so that no change is missed.
            changed.as_mut().enable();
            {
                let mut state = self.pace.state();
                if state.has_room(to) {
                    if let Some(from) = self.place.replace(to) {
                        *state.count(from) -= 1;
                    }
                    *state.count(to) += 1;
                    break;
                }
            }
            changed.await;
        }
        self.pace.changed.notify_waiters();
    }

    /// Lets others ask the host and the source, because the answer has arrived. A place in the refresh
    /// is held until this is dropped, so that few answers are read at a time.
    fn answered(&mut self) {
        let Some((host, source)) = self.asks.take() else {
            return;
        };
        let mut state = self.pace.state();
        if let Some(running) = state.hosts.get_mut(&host) {
            *running -= 1;
            if *running == 0 {
                state.hosts.remove(&host);
            }
        }
        if let Some((id, gap)) = source {
            // From the end, so that a slow answer does not use up the gap.
            let end = Instant::now() + gap;
            state.sources.insert(id, Asked::Until(end));
        }
        drop(state);
        self.pace.changed.notify_waiters();
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.answered();
        if let Some(place) = self.place {
            *self.pace.state().count(place) -= 1;
            self.pace.changed.notify_waiters();
        }
    }
}

/// Leaves the queue when it is dropped, also by somebody who gave up.
pub(super) struct InQueue<P: Deref<Target = Pace>> {
    pace: P,
    number: u64,
    wanted: Wanted,
}

impl<P: Deref<Target = Pace>> InQueue<P> {
    fn enter(pace: P, wanted: Wanted) -> Self {
        let mut state = pace.state();
        let number = state.next;
        state.next += 1;
        state.waiting.push((number, wanted.clone()));
        drop(state);
        InQueue {
            pace,
            number,
            wanted,
        }
    }
}

impl<P: Deref<Target = Pace>> Drop for InQueue<P> {
    fn drop(&mut self) {
        let mut state = self.pace.state();
        state.waiting.retain(|(number, _)| *number != self.number);
        drop(state);
        self.pace.changed.notify_waiters();
    }
}

impl Pace {
    /// Notes whether a host wants a pause, from its answer to a request that began at `start`.
    pub(crate) fn heard<B>(&self, asked: &Url, answer: &Response<B>, start: std::time::Instant) {
        let answered = &answer.final_url;
        // A site may send each request from one of its names to another.
        let asked = Some(asked).filter(|asked| same_site(asked, answered));
        for url in asked.into_iter().chain([answered]) {
            if let Some(pause) = wanted_pause(answer) {
                self.pause(url, pause);
            } else if !matches!(answer.status, 429 | 503) {
                self.resume(url, start);
            }
        }
    }

    /// Notes that there is a network.
    pub(crate) fn heard_from_outside(&self) {
        self.state().last_answer = Some(Timestamp::now());
    }

    pub(crate) fn last_answer(&self) -> Option<Timestamp> {
        self.state().last_answer
    }

    /// Whether a refresh asks or reads feeds now.
    pub(crate) fn is_refreshing(&self) -> bool {
        let state = self.state();
        state.places + state.silent + state.back > 0
    }

    /// Keeps automatic requests from a host for this long, but no longer than a day.
    pub(super) fn pause(&self, url: &Url, wait: Duration) {
        let pause = Pause {
            asked: std::time::Instant::now(),
            end: after(wait, MAX_WAIT),
        };
        let now = Timestamp::now();
        let mut state = self.state();
        state.pauses.retain(|_, pause| pause.holds(now));
        state.pauses.insert(Host::of(url), pause);
    }

    /// Ends the pause of a host that asked for none in its answer to a later request, from `start`.
    fn resume(&self, url: &Url, start: std::time::Instant) {
        let host = Host::of(url);
        let mut state = self.state();
        state
            .pauses
            .retain(|other, pause| *other != host || pause.asked >= start);
    }

    /// Whether a host wants a pause now. For a request of the user only what it said since then
    /// counts: a click may ask once more.
    pub(crate) fn is_paused(&self, url: &Url, clicked: Option<std::time::Instant>) -> bool {
        self.is_host_paused(&Host::of(url), clicked)
    }

    pub(crate) fn is_host_paused(&self, host: &Host, clicked: Option<std::time::Instant>) -> bool {
        let state = self.state();
        state.pauses.get(host).is_some_and(|pause| {
            pause.holds(Timestamp::now()) && clicked.is_none_or(|clicked| pause.asked >= clicked)
        })
    }

    #[cfg(test)]
    pub(super) fn end_of_pause(&self, url: &Url) -> Option<Timestamp> {
        self.state()
            .pauses
            .get(&Host::of(url))
            .map(|pause| pause.end)
    }

    pub fn new() -> Pace {
        Pace::default()
    }

    /// Sets how long a feed of a refresh keeps its place while its server says nothing, which is
    /// `PATIENCE` otherwise.
    pub fn patient_for(self, patience: Duration) -> Pace {
        Pace { patience, ..self }
    }

    /// Waits for the host of `url` and the gap of `source`, which is `None` for a page. A page goes
    /// first, because somebody is reading. Call the fetcher only then, so that its time limit begins
    /// after the wait. The host is that of the address that is asked, not those that it redirects to.
    pub async fn turn<'a>(&'a self, url: &Url, source: Option<&dyn Source>) -> Turn<'a> {
        self.start(InQueue::enter(self, Wanted::new(url, source)))
            .await
    }

    /// Waits for the turn of a page that nobody waits for.
    pub(crate) async fn turn_in_background<'a>(&'a self, url: &Url) -> Turn<'a> {
        let wanted = Wanted {
            in_background: true,
            ..Wanted::new(url, None)
        };
        self.start(InQueue::enter(self, wanted)).await
    }

    /// Also waits for one of the 6 places of a refresh. Whoever waits for a host or a source holds
    /// none of them.
    pub(crate) async fn turn_in_refresh<'a>(&'a self, url: &Url, source: &dyn Source) -> Turn<'a> {
        let wanted = Wanted::in_refresh(url, source, 0);
        self.start(InQueue::enter(self, wanted)).await
    }

    /// Stands in line for `turn_in_refresh` from now on, for a task that has yet to begin: `start`
    /// waits for the turn. `later` is how many that come later may go first.
    pub(super) fn line_up(
        self: &Arc<Self>,
        url: &Url,
        source: &dyn Source,
        later: u64,
    ) -> InQueue<Arc<Pace>> {
        InQueue::enter(self.clone(), Wanted::in_refresh(url, source, later))
    }

    /// Waits for the turn of somebody who stands in line.
    pub(super) async fn start<P: Deref<Target = Pace>>(&self, place: InQueue<P>) -> Turn<'_> {
        let wanted = place.wanted.clone();
        loop {
            let mut changed = pin!(self.changed.notified());
            // Before looking, so that no change is missed.
            changed.as_mut().enable();
            let gap_end = {
                let mut state = self.state();
                let now = Instant::now();
                if state.first(now) == Some(place.number) {
                    state.start(&wanted);
                    break;
                }
                state.gap_end(&wanted, now)
            };
            match gap_end {
                Some(end) => tokio::select! {
                    () = changed => {}
                    () = sleep_until(end) => {}
                },
                None => changed.await,
            }
        }
        // This tells the others, of whom the next may start too.
        drop(place);
        Turn {
            pace: self,
            asks: Some((wanted.host, wanted.source)),
            place: wanted.in_refresh.then_some(Place::Taken),
            alone: None,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Each change is whole before anything can panic.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::sources::FeedSource;

    /// Several slow hosts would otherwise fill the places with feeds that nobody asks, and all others
    /// would stand behind them.
    #[test]
    fn whoever_waits_for_a_host_holds_no_place_of_the_refresh() {
        let pace = Pace::new();
        let mut seen = Context::from_waker(Waker::noop());
        let hosts = ["slow", "late", "a", "b", "c"]
            .map(|name| -> Url { format!("https://{name}.example/feed").parse().unwrap() });
        let [slow, late, a, b, c] = &hosts;
        // Four of each slow host come first, as many as a refresh lets in.
        let mut turns: Vec<_> = [slow, slow, slow, slow, late, late, late, late, a, b, c]
            .map(|host| Box::pin(pace.turn_in_refresh(host, &FeedSource)))
            .into();
        // Nothing here waits for time, so one look tells who may start.
        let mut started = turns
            .iter_mut()
            .map(|turn| match turn.as_mut().poll(&mut seen) {
                Poll::Ready(turn) => Some(turn),
                Poll::Pending => None,
            })
            .collect::<Vec<_>>();
        let who = |started: &[Option<Turn>]| -> Vec<usize> {
            let all = started.iter().enumerate();
            all.filter(|(_, turn)| turn.is_some())
                .map(|(n, _)| n)
                .collect()
        };
        assert_eq!(who(&started), [0, 1, 4, 5, 8, 9], "six, and two of a host");
        // A place that is free goes to the first whose host is free too.
        started[8] = None;
        for n in [2, 3, 6, 7] {
            assert!(turns[n].as_mut().poll(&mut seen).is_pending(), "{n}");
        }
        let last = turns[10].as_mut().poll(&mut seen);
        assert!(last.is_ready());
    }

    /// The user may open an article of a site whose pages are searched for pictures.
    #[test]
    fn what_nobody_waits_for_leaves_room_and_goes_last() {
        let pace = Pace::new();
        let mut seen = Context::from_waker(Waker::noop());
        let url: Url = "https://a.example/a".parse().unwrap();
        let mut first = pin!(pace.turn_in_background(&url));
        let Poll::Ready(first) = first.as_mut().poll(&mut seen) else {
            panic!("nobody asks this host");
        };
        let mut quiet = pin!(pace.turn_in_background(&url));
        assert!(
            quiet.as_mut().poll(&mut seen).is_pending(),
            "one is left free"
        );
        let mut page = pin!(pace.turn(&url, None));
        let Poll::Ready(page) = page.as_mut().poll(&mut seen) else {
            panic!("the user need not wait");
        };
        let mut feed = pin!(pace.turn_in_refresh(&url, &FeedSource));
        assert!(feed.as_mut().poll(&mut seen).is_pending());
        drop((first, page));
        assert!(
            quiet.as_mut().poll(&mut seen).is_pending(),
            "a feed goes first"
        );
        assert!(!pace.is_refreshing());
        assert!(feed.as_mut().poll(&mut seen).is_ready());
    }

    /// Whatever the order in which the tasks begin.
    #[test]
    fn whoever_lets_later_ones_go_first_is_not_last() {
        let pace = Arc::new(Pace::new());
        let feed = |n: u64| format!("https://{n}.example/feed").parse().unwrap();
        let mut seen = Context::from_waker(Waker::noop());
        let full: Vec<_> = (0..6)
            .map(|n| pace.line_up(&feed(n), &FeedSource, 0))
            .map(|place| match pin!(pace.start(place)).poll(&mut seen) {
                Poll::Ready(turn) => turn,
                Poll::Pending => panic!("there is room"),
            })
            .collect();
        let patient = pace.line_up(&feed(6), &FeedSource, 250);
        let later = (7..300).map(|n| pace.line_up(&feed(n), &FeedSource, 0));
        let mut later: Vec<_> = later.collect();
        drop(full);
        let next = || pace.state().first(Instant::now());
        for _ in 1..250 {
            assert_eq!(next(), Some(later[0].number));
            later.remove(0);
        }
        assert_eq!(next(), Some(patient.number));
    }

    /// Many silent servers could send 30 MB each at the same moment.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_late_answer_is_loaded_only_in_a_place() {
        let server = wiremock::MockServer::start().await;
        let answer = wiremock::ResponseTemplate::new(200)
            .set_body_string("late")
            .set_delay(Duration::from_millis(100));
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(answer)
            .mount(&server)
            .await;
        let link: Url = server.uri().parse().unwrap();
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let fetcher = Fetcher::new([place].into());
        let pace = Pace::new().patient_for(Duration::ZERO);
        let loaded = Arc::new(AtomicU64::new(0));
        let request = Request {
            read: Some(loaded.clone()),
            ..FeedSource.plan(&link)
        };
        let mut late = pace.turn_in_refresh(&link, &FeedSource).await;
        let mut asking = Box::pin(late.ask(&fetcher, request));
        let limit = Duration::from_secs(60);
        let others = async {
            let mut others = vec![];
            for n in 0..6 {
                let other = format!("https://{n}.example/").parse().unwrap();
                others.push(pace.turn_in_refresh(&other, &FeedSource).await);
            }
            while pace.state().back == 0 {
                sleep(Duration::from_millis(5)).await;
            }
            others
        };
        let mut others = tokio::select! {
            _ = &mut asking => panic!("there is no place"),
            others = tokio::time::timeout(limit, others) => others.expect("it gave its place away"),
        };
        assert_eq!(loaded.load(Ordering::Relaxed), 0);
        // It goes before whoever wants to begin, and what is given up holds nothing.
        others.pop();
        assert_eq!(pace.state().places, 5);
        let new = "https://new.example/".parse().unwrap();
        let mut new = Box::pin(pace.turn_in_refresh(&new, &FeedSource));
        assert!(
            new.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert_eq!(asking.await.unwrap().body, "late");
        assert!(pace.is_refreshing());
        drop((late, others, new));
        assert!(!pace.is_refreshing());
    }

    /// A restart for an update and a click wait until all that are asked have ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_wait_for_a_place_is_part_of_the_time_limit() {
        let server = wiremock::MockServer::start().await;
        let answer = wiremock::ResponseTemplate::new(200).set_delay(Duration::from_millis(100));
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(answer)
            .mount(&server)
            .await;
        let link: Url = server.uri().parse().unwrap();
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let fetcher = Fetcher::new([place].into()).https_only(Duration::from_secs(1));
        let pace = Pace::new().patient_for(Duration::ZERO);
        let mut late = pace.turn_in_refresh(&link, &FeedSource).await;
        let mut asking = Box::pin(late.ask(&fetcher, FeedSource.plan(&link)));
        let others = async {
            let mut others = vec![];
            for n in 0..6 {
                let other = format!("https://{n}.example/").parse().unwrap();
                others.push(pace.turn_in_refresh(&other, &FeedSource).await);
            }
            others
        };
        let _others = tokio::select! {
            _ = &mut asking => panic!("it has a place for its answer"),
            others = others => others,
        };
        // They keep all places for good.
        let ended = tokio::time::timeout(Duration::from_secs(60), asking).await;
        assert_eq!(ended.expect("it ends").err(), Some(FetchError::Timeout));
    }

    /// Fewer icons are fetched during a refresh.
    #[tokio::test]
    async fn a_refresh_goes_on_while_feeds_have_no_place() {
        let pace = Pace::new();
        let link = "https://a.example/".parse().unwrap();
        let mut turn = pace.turn_in_refresh(&link, &FeedSource).await;
        for place in [Place::Silent, Place::Back] {
            turn.move_to(place).await;
            assert_eq!(pace.state().places, 0);
            assert!(pace.is_refreshing());
        }
        drop(turn);
        assert!(!pace.is_refreshing());
    }

    #[test]
    fn a_silent_server_keeps_a_place_for_3_seconds_if_nothing_else_is_said() {
        assert_eq!(Pace::new().patience, Duration::from_secs(3));
    }

    /// A link without `www.` leads to one with it. The next request goes to the first again.
    #[test]
    fn a_pause_holds_for_the_host_that_was_asked_when_it_is_the_same_site() {
        let url = |host: &str| -> Url { format!("https://{host}/a").parse().unwrap() };
        let answer = |status, host: &str| Response {
            final_url: url(host),
            status,
            content_type: None,
            body: String::new(),
            etag: None,
            last_modified: None,
            retry_after: (status == 429).then_some(Duration::from_secs(3600)),
        };
        let (asked, www, other) = (url("a.example"), url("www.a.example"), url("b.example"));
        let pace = Pace::new();
        let start = std::time::Instant::now();
        pace.heard(&asked, &answer(429, "www.a.example"), start);
        assert!(pace.is_paused(&asked, None) && pace.is_paused(&www, None));
        let later = std::time::Instant::now() + Duration::from_secs(1);
        pace.heard(&asked, &answer(200, "www.a.example"), later);
        assert!(!pace.is_paused(&asked, None) && !pace.is_paused(&www, None));
        // One busy site is no reason to leave a whole shortener alone.
        pace.heard(&asked, &answer(429, "b.example"), start);
        assert!(!pace.is_paused(&asked, None) && pace.is_paused(&other, None));
    }
}
