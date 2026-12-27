//! Keeps the feeds up to date while the app is open.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use feedstone_core::{
    pipeline,
    store::{FeedError, FetchState},
};
use jiff::{SignedDuration, Timestamp};
use tauri::{
    AppHandle, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use tokio::{
    sync::{Mutex, Semaphore},
    task::JoinSet,
    time::sleep,
};
use uuid::Uuid;

use crate::{
    api::ErrorCode,
    backend::{Backend, backend},
};

const AT_ONCE: usize = 6;
/// How often to look for feeds that are due. Each says when, and 30 minutes is usual. Looking often
/// also means that they are fetched soon after the computer slept, which stops timers.
const LOOK: Duration = Duration::from_secs(60);
/// How soon to try again when a feed could not be reached at all. Usually that is this computer
/// being offline, and then the feed must not wait longer and longer, as after its own failures.
const OFFLINE_RETRY: Duration = Duration::from_secs(5 * 60);
/// How often to delete old images.
const CLEAN: SignedDuration = SignedDuration::from_hours(24);
/// The pipeline never waits longer than this.
const LONGEST_WAIT: SignedDuration = SignedDuration::from_hours(24);

/// Which feeds to fetch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Due,
    /// The user asked.
    All,
}

/// When each feed was last fetched. Whoever holds it refreshes, so one refresh runs at a time.
#[derive(Default)]
pub struct Refreshes(Mutex<HashMap<Uuid, Instant>>);

/// Refreshes now, and then for as long as the app runs.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    spawn(async move {
        let mut cleaned: Option<Timestamp> = None;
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
            sleep(LOOK).await;
        }
    });
}

impl Backend {
    /// Refreshes feeds and tells the UI once. One that fails keeps its error for the list of feeds.
    pub async fn refresh(&self, which: Which) -> Result<(), ErrorCode> {
        let asked = Instant::now();
        let mut fetched = self.refreshes.0.lock().await;
        let now = Timestamp::now();
        let mut feeds = Vec::new();
        for feed in self.store.feeds()? {
            // Another refresh may have fetched it while this one waited.
            let last = fetched.get(&feed.id);
            if last.is_some_and(|at| *at >= asked) {
                continue;
            }
            // A state that cannot be read must not keep a feed from being fetched.
            let state = || self.store.fetch_state(feed.id).unwrap_or_default();
            if which == Which::All || is_due(&state(), now, last.map(Instant::elapsed)) {
                feeds.push(feed.id);
            }
        }
        if feeds.is_empty() {
            return Ok(());
        }
        let started = Instant::now();
        for_each(&feeds, |feed| {
            let (fetcher, store) = (self.fetcher.clone(), self.store.clone());
            async move {
                // The store keeps the error.
                let _ = pipeline::refresh(feed, &fetcher, &store).await;
            }
        })
        .await;
        fetched.extend(feeds.into_iter().map(|feed| (feed, started)));
        drop(fetched);
        self.changed();
        Ok(())
    }
}

/// `since` is how long ago the feed was last fetched, if it was since the start of the app. A time
/// that is too far away comes from a wrong clock.
fn is_due(state: &FetchState, now: Timestamp, since: Option<Duration>) -> bool {
    let was_offline = state.last_error == Some(FeedError::Network);
    let is_time = |next: Timestamp| next <= now || next.duration_since(now) > LONGEST_WAIT;
    state.next_at.is_none_or(is_time)
        || was_offline && since.is_none_or(|since| since >= OFFLINE_RETRY)
}

/// Works on every feed, a few at once. One that panics stops no other.
async fn for_each<F>(feeds: &[Uuid], work: impl Fn(Uuid) -> F)
where
    F: Future<Output = ()> + Send + 'static,
{
    let places = Arc::new(Semaphore::new(AT_ONCE));
    let mut tasks = JoinSet::new();
    for feed in feeds {
        let (places, work) = (places.clone(), work(*feed));
        tasks.spawn(async move {
            let _place = places.acquire().await;
            work.await;
        });
    }
    while tasks.join_next().await.is_some() {}
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test]
    async fn six_at_once_and_a_panic_stops_no_other() {
        let feeds: Vec<_> = (0..20).map(Uuid::from_u128).collect();
        let (running, most, done) =
            <(Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>)>::default();
        for_each(&feeds, |feed| {
            let (running, most, done) = (running.clone(), most.clone(), done.clone());
            async move {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                sleep(Duration::from_millis(20)).await;
                running.fetch_sub(1, Ordering::SeqCst);
                assert!(feed.as_u128() % 5 != 0, "a panic on purpose");
                done.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;
        assert_eq!(most.load(Ordering::SeqCst), 6);
        assert_eq!(done.load(Ordering::SeqCst), 16);
    }

    #[test]
    fn a_feed_is_due_at_its_time_and_after_a_wrong_clock() {
        let now: Timestamp = "2026-12-27T10:00:00Z".parse().unwrap();
        let due = |next: Option<&str>| {
            let next_at = next.map(|next| next.parse().unwrap());
            is_due(
                &FetchState {
                    next_at,
                    ..FetchState::default()
                },
                now,
                None,
            )
        };
        assert!(due(None));
        assert!(due(Some("2026-12-27T10:00:00Z")));
        assert!(due(Some("2026-12-26T10:00:00Z")));
        assert!(!due(Some("2026-12-27T10:00:01Z")));
        assert!(!due(Some("2026-12-28T10:00:00Z")));
        assert!(due(Some("2027-12-27T10:00:00Z")));
    }

    #[test]
    fn a_feed_that_could_not_be_reached_does_not_wait_longer_and_longer() {
        let now: Timestamp = "2026-12-27T10:00:00Z".parse().unwrap();
        let due = |error, minutes: Option<u64>| {
            let state = FetchState {
                next_at: Some(now + SignedDuration::from_hours(8)),
                last_error: Some(error),
                ..FetchState::default()
            };
            is_due(
                &state,
                now,
                minutes.map(|minutes| Duration::from_secs(minutes * 60)),
            )
        };
        assert!(due(FeedError::Network, None), "at the start of the app");
        assert!(!due(FeedError::Network, Some(4)));
        assert!(due(FeedError::Network, Some(5)));
        assert!(!due(FeedError::Server, None));
        assert!(!due(FeedError::Server, Some(60)));
    }
}
