//! Keeps the feeds up to date while the app is open. How a refresh works is in core.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub use feedstone_core::pipeline::Which;
use jiff::{SignedDuration, Timestamp};
use tauri::{
    AppHandle, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use tokio::time::sleep;

use crate::{
    api::ErrorCode,
    backend::{Backend, backend, local_day, lock},
};

/// How often to look for feeds that are due. Each says when, and 15 minutes is the shortest wait.
/// Looking often also means that they are fetched soon after the computer slept, which stops timers.
const LOOK: Duration = Duration::from_secs(60);
/// How often to look after the computer slept, while feeds wait for the network. It is often not there
/// yet, and a refresh without it leaves the feeds for 5 minutes.
const SOON: Duration = Duration::from_secs(10);
/// For how many looks. A clock that jumps costs no more than these.
const LOOKS_SOON: u32 = 12;
/// How much longer than planned a pause takes when the computer slept, and not only was busy.
const SLEPT: SignedDuration = SignedDuration::from_secs(30);
/// The least time between two refreshes that the user asks for. A script in the UI could ask without
/// pause, and each time all feeds would be asked.
pub const REFRESH_WAIT: Duration = Duration::from_secs(10);
/// The same after one that found no network. Not none: a server that takes connections and hangs up
/// looks the same, and a script in the UI could call without pause.
const OFFLINE_REFRESH_WAIT: Duration = Duration::from_secs(2);
/// How often to delete old images and small copies.
const CLEAN: SignedDuration = SignedDuration::from_hours(24);

/// Refreshes now, and then for as long as the app runs.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    spawn(async move {
        let mut cleaned: Option<Timestamp> = None;
        let mut waking = Waking::default();
        // Not after the first refresh, which one dead site can hold up. Feeds from before have no icon yet.
        if let Ok(backend) = backend(&app) {
            backend.fetch_pictures();
        }
        loop {
            // Without a store there is nothing to refresh, and the commands say so.
            if let Ok(backend) = backend(&app) {
                // On its own, so that a panic does not end the loop.
                let refreshing = backend.clone();
                let _ = spawn(async move { refreshing.refresh(Which::Due).await }).await;
                let now = Timestamp::now();
                if cleaned.is_none_or(|at| now.duration_since(at) >= CLEAN) {
                    cleaned = Some(now);
                    // After a failure, the next day is soon enough.
                    let cleaning = backend.clone();
                    let _ = spawn_blocking(move || cleaning.clean(now)).await;
                    // Those whose files are gone, and what had to wait for another day.
                    backend.fetch_pictures();
                }
            }
            while !waking.wait(&System, || backend(&app)).await {}
        }
    });
}

/// Whether the computer slept, from the time that a pause was to take and the time that passed by the
/// clock, which goes on during sleep on every system.
fn slept(planned: Duration, passed: SignedDuration) -> bool {
    let planned = SignedDuration::try_from(planned).unwrap_or(SignedDuration::MAX);
    passed.saturating_sub(planned) > SLEPT
}

/// The clock and the pauses of the loop. A test has its own, so that it does not wait.
trait Clock {
    fn now(&self) -> Timestamp;
    fn pause(&self, length: Duration) -> impl Future<Output = ()> + Send;
}

struct System;

impl Clock for System {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn pause(&self, length: Duration) -> impl Future<Output = ()> + Send {
        sleep(length)
    }
}

/// How often the loop looks.
#[derive(Default)]
struct Waking {
    /// How many looks are left that come soon, because the computer slept.
    left: u32,
}

impl Waking {
    fn pause(&self) -> Duration {
        if self.left > 0 { SOON } else { LOOK }
    }

    /// Waits for the next look. False when it is left out, because no feed waits for the network.
    async fn wait(
        &mut self,
        clock: &impl Clock,
        backend: impl FnOnce() -> Result<Arc<Backend>, ErrorCode>,
    ) -> bool {
        let (pause, start) = (self.pause(), clock.now());
        clock.pause(pause).await;
        let has_slept = slept(pause, clock.now().duration_since(start));
        let mut offline = 0;
        if (has_slept || self.left > 0)
            && let Ok(backend) = backend()
        {
            // After an error the feeds come as planned.
            let hastened = spawn_blocking(move || backend.store.hasten_offline().unwrap_or(0));
            offline = hastened.await.unwrap_or(0);
        }
        self.looks(has_slept, offline)
    }

    /// Whether to look after a pause. `offline` is how many feeds wait for the network.
    fn looks(&mut self, has_slept: bool, offline: usize) -> bool {
        if has_slept {
            self.left = LOOKS_SOON;
            return true;
        }
        if self.left > 0 && offline == 0 {
            self.left = 0;
            return false;
        }
        self.left = self.left.saturating_sub(1);
        true
    }
}

/// When the user may ask for a refresh.
pub struct Clicks {
    /// How long the next one waits, unless the last one brought nothing.
    wait: Duration,
    /// When the last one started, and how long the next one waits after it.
    last: Option<(Instant, Duration)>,
}

impl Clicks {
    pub fn new(wait: Duration) -> Clicks {
        Clicks { wait, last: None }
    }

    /// Whether one may start now, which then counts as started.
    fn may_refresh(&mut self, now: Instant) -> bool {
        let may = self
            .last
            .is_none_or(|(started, wait)| now.saturating_duration_since(started) >= wait);
        if may {
            self.last = Some((now, self.wait));
        }
        may
    }

    /// Lets the next one start sooner, because the one from this moment brought nothing.
    fn shorten(&mut self, started: Instant, to: Duration) {
        if let Some((last, wait)) = &mut self.last
            && *last == started
        {
            *wait = to.min(*wait);
        }
    }
}

impl Backend {
    /// Refreshes all feeds because the user asked, unless the last time was just now: see
    /// [`Clicks`]. The answer is the same then. After an error the user may try again at once, and
    /// without a network after [`OFFLINE_REFRESH_WAIT`].
    pub async fn refresh_asked(self: &Arc<Self>) -> Result<(), ErrorCode> {
        self.refresh_asked_at(Instant::now()).await
    }

    async fn refresh_asked_at(self: &Arc<Self>, now: Instant) -> Result<(), ErrorCode> {
        if !lock(&self.clicks).may_refresh(now) {
            return Ok(());
        }
        let refreshed = self.refresh(Which::All).await;
        if refreshed.is_err() {
            // The user sees "Try again", and a click that is ignored would answer that all is well.
            lock(&self.clicks).shorten(now, Duration::ZERO);
        } else if self.refresher.was_offline() {
            lock(&self.clicks).shorten(now, OFFLINE_REFRESH_WAIT);
        }
        refreshed
    }

    /// Refreshes feeds and tells the UI, also while articles still arrive. A feed that fails keeps
    /// its error for the list of feeds.
    pub async fn refresh(self: &Arc<Self>, which: Which) -> Result<(), ErrorCode> {
        let refreshed = self.refresher.refresh(which, local_day, || self.changed());
        let refreshed = refreshed.await;
        // Most looks find nothing that is due, and then the UI has nothing to load.
        if !matches!(refreshed, Ok(false)) {
            self.changed();
            self.fetch_pictures();
        }
        // Also when nothing was due: a search that finds its index damaged leaves all of it to this.
        self.catch_up();
        refreshed?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::PathBuf, sync::Mutex};

    use feedstone_core::{
        fetch::Fetcher,
        store::{FeedError, FetchState, Store},
    };
    use uuid::Uuid;

    use super::*;
    use crate::dialogs::Nobody;

    /// Only the pause is measured, so a refresh may take as long as it likes.
    #[test]
    fn slept_tells_sleep_from_a_slow_refresh() {
        for pause in [LOOK, SOON] {
            let passed = |more: i64| SignedDuration::try_from(pause).unwrap() + seconds(more);
            // A busy computer is late.
            for more in [0, 1, 30] {
                assert!(!slept(pause, passed(more)), "{more}");
            }
            for more in [31, 3600, 1_000_000_000] {
                assert!(slept(pause, passed(more)), "{more}");
            }
            // The clock was set back.
            for passed in [seconds(-3600), SignedDuration::MIN] {
                assert!(!slept(pause, passed));
            }
        }
    }

    fn seconds(count: i64) -> SignedDuration {
        SignedDuration::from_secs(count)
    }

    #[test]
    fn after_sleep_the_loop_looks_often_while_feeds_wait_for_the_network() {
        let mut waking = Waking::default();
        assert_eq!(waking.pause(), LOOK);
        assert!(waking.looks(false, 0), "as always");
        assert_eq!(waking.pause(), LOOK);

        // At once, as nobody knows yet whether there is a network.
        assert!(waking.looks(true, 0));
        for _ in 0..12 {
            assert_eq!(waking.pause(), SOON);
            assert!(waking.looks(false, 3));
        }
        assert_eq!(waking.pause(), LOOK, "not for good");

        assert!(waking.looks(true, 3));
        assert!(waking.looks(false, 3));
        assert!(!waking.looks(false, 0), "none waits any more");
        assert_eq!(waking.pause(), LOOK);
    }

    /// Refused before anything is sent.
    const REFUSED: &str = "http://127.0.0.1:1/feed";

    /// With one feed, and the folder, which the test removes.
    fn with_feed(link: &str, fetcher: Fetcher) -> (Arc<Backend>, Uuid, PathBuf) {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
        let feed = store.add_feed(&link.parse().unwrap(), "", None).unwrap();
        let backend = Backend::new(
            store,
            &folder,
            Arc::new(fetcher),
            Arc::new(|_| Ok(())),
            Arc::new(Nobody),
            Box::new(|_| ()),
            REFRESH_WAIT,
        );
        (Arc::new(backend), feed, folder)
    }

    /// Each pause takes no time, but the clock goes on by its length and what the computer slept.
    struct Fake {
        now: Mutex<Timestamp>,
        sleeps: Mutex<SignedDuration>,
        pauses: Mutex<Vec<Duration>>,
    }

    impl Clock for Fake {
        fn now(&self) -> Timestamp {
            *lock(&self.now)
        }

        async fn pause(&self, length: Duration) {
            lock(&self.pauses).push(length);
            let slept = std::mem::take(&mut *lock(&self.sleeps));
            *lock(&self.now) += SignedDuration::try_from(length).unwrap() + slept;
        }
    }

    /// What joins the parts: the clock, the store and how often the loop looks.
    #[test]
    fn after_sleep_feeds_that_wait_for_the_network_are_due_at_each_look() {
        let (backend, feed, folder) = with_feed(REFUSED, Fetcher::new(HashSet::new()));
        let clock = Fake {
            now: Mutex::new(Timestamp::now()),
            sleeps: Mutex::default(),
            pauses: Mutex::default(),
        };
        let store = backend.store.clone();
        let later = Timestamp::now() + SignedDuration::from_mins(5);
        let fails = |error| {
            let state = FetchState {
                next_at: Some(later),
                last_error: error,
                ..FetchState::default()
            };
            store.set_fetch_state(feed, &state).unwrap();
        };
        let mut waking = Waking::default();
        // Whether it looks, whether the feed is due then, and how long the pause was.
        let mut wait = |slept: i64| {
            *lock(&clock.sleeps) = seconds(slept);
            let looks = waking.wait(&clock, || Ok(backend.clone()));
            let looks = tauri::async_runtime::block_on(looks);
            let is_due = store.fetch_state(feed).unwrap().next_at < Some(later);
            (looks, is_due, lock(&clock.pauses).pop().unwrap())
        };
        fails(Some(FeedError::Network));
        assert_eq!(wait(0), (true, false, LOOK), "nobody slept");
        assert_eq!(wait(3600), (true, true, LOOK));
        for _ in 0..2 {
            fails(Some(FeedError::Network));
            assert_eq!(wait(0), (true, true, SOON));
        }
        fails(None);
        assert_eq!(wait(0), (false, false, SOON), "none waits any more");
        assert_eq!(wait(0), (true, false, LOOK));
        drop((backend, store));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Asks at these times, in milliseconds, and tells which of them ran.
    fn check_clicks(link: &str, fetcher: Fetcher, steps: &[(u64, bool)]) {
        let (backend, feed, folder) = with_feed(link, fetcher);
        let store = backend.store.clone();
        let start = Instant::now();
        for &(after, runs) in steps {
            // Only a refresh that runs sets it again.
            store.set_fetch_state(feed, &FetchState::default()).unwrap();
            let at = start + Duration::from_millis(after);
            let answer = tauri::async_runtime::block_on(backend.refresh_asked_at(at));
            assert!(answer.is_ok());
            let error = store.fetch_state(feed).unwrap().last_error;
            assert_eq!(error.is_some(), runs, "{after}");
        }
        drop((backend, store));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A script in the UI could call it without pause.
    #[test]
    fn refresh_asked_starts_at_most_every_10_seconds() {
        let steps = [
            (0, true),
            (0, false),
            (9_999, false),
            (10_000, true),
            (19_999, false),
            (20_000, true),
        ];
        check_clicks(REFUSED, Fetcher::new(HashSet::new()), &steps);
    }

    /// The user may try again soon, but a script still cannot call it without pause.
    #[test]
    fn without_a_network_refresh_asked_starts_at_most_every_2_seconds() {
        // Each request fails at once.
        let fetcher = Fetcher::new(HashSet::new()).https_only(Duration::ZERO);
        let steps = [
            (0, true),
            (0, false),
            (1_999, false),
            (2_000, true),
            (3_999, false),
            (4_000, true),
        ];
        check_clicks("https://a.example/feed", fetcher, &steps);
    }
}
