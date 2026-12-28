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
/// How often to delete old images.
const CLEAN: SignedDuration = SignedDuration::from_hours(24);

/// Refreshes now, and then for as long as the app runs.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    spawn(async move {
        let mut cleaned: Option<Timestamp> = None;
        let mut waking = Waking::default();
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
                    let _ = spawn_blocking(move || backend.clean(now)).await;
                }
            }
            while !waking.wait(&app).await {}
        }
    });
}

/// Whether the computer slept, from the time that a pause was to take and the time that passed by the
/// clock, which goes on during sleep on every system.
fn slept(planned: Duration, passed: SignedDuration) -> bool {
    let planned = SignedDuration::try_from(planned).unwrap_or(SignedDuration::MAX);
    passed.saturating_sub(planned) > SLEPT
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
    async fn wait<R: Runtime>(&mut self, app: &AppHandle<R>) -> bool {
        let (pause, start) = (self.pause(), Timestamp::now());
        sleep(pause).await;
        let has_slept = slept(pause, Timestamp::now().duration_since(start));
        let mut offline = 0;
        if (has_slept || self.left > 0)
            && let Ok(backend) = backend(app)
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
    /// The least time between two that start.
    wait: Duration,
    /// When the last one started.
    last: Option<Instant>,
}

impl Clicks {
    pub fn new(wait: Duration) -> Clicks {
        Clicks { wait, last: None }
    }

    /// Whether one may start now, which then counts as started.
    fn may_refresh(&mut self, now: Instant) -> bool {
        let last = self.last;
        let may = last.is_none_or(|last| now.saturating_duration_since(last) >= self.wait);
        if may {
            self.last = Some(now);
        }
        may
    }
}

impl Backend {
    /// Refreshes all feeds because the user asked, unless the last time was just now: see
    /// [`Clicks`]. The answer is the same then.
    pub async fn refresh_asked(self: &Arc<Self>) -> Result<(), ErrorCode> {
        self.refresh_asked_at(Instant::now()).await
    }

    async fn refresh_asked_at(self: &Arc<Self>, now: Instant) -> Result<(), ErrorCode> {
        if !lock(&self.clicks).may_refresh(now) {
            return Ok(());
        }
        self.refresh(Which::All).await
    }

    /// Refreshes feeds and tells the UI, also while articles still arrive. A feed that fails keeps
    /// its error for the list of feeds.
    pub async fn refresh(self: &Arc<Self>, which: Which) -> Result<(), ErrorCode> {
        let refreshed = self.refresher.refresh(which, local_day, || self.changed());
        let refreshed = refreshed.await;
        // Most looks find nothing that is due, and then the UI has nothing to load.
        if !matches!(refreshed, Ok(false)) {
            self.changed();
        }
        // Also when nothing was due: a search that finds its index damaged leaves all of it to this.
        self.catch_up();
        refreshed?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use feedstone_core::{fetch::Fetcher, store::Store};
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

    /// A script in the UI could call it without pause.
    #[test]
    fn refresh_asked_starts_at_most_every_10_seconds() {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
        // It is refused before anything is sent, and each time counts.
        let link = "http://127.0.0.1:1/feed".parse().unwrap();
        let feed = store.add_feed(&link, "", None).unwrap();
        let backend = Arc::new(Backend::new(
            store.clone(),
            folder.join("images"),
            Arc::new(Fetcher::new(HashSet::new())),
            Arc::new(|_| Ok(())),
            Arc::new(Nobody),
            Box::new(|| ()),
            REFRESH_WAIT,
        ));
        let start = Instant::now();
        for (after, count) in [
            (0, 1),
            (0, 1),
            (9_999, 1),
            (10_000, 2),
            (19_999, 2),
            (20_000, 3),
        ] {
            let at = start + Duration::from_millis(after);
            let answer = tauri::async_runtime::block_on(backend.refresh_asked_at(at));
            assert!(answer.is_ok());
            assert_eq!(store.fetch_state(feed).unwrap().failures, count, "{after}");
        }
        drop((backend, store));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
