//! Keeps the feeds up to date while the app is open.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use feedstone_core::pipeline;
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
    backend::{Backend, backend, local_day},
};

const AT_ONCE: usize = 6;
/// How often to look for feeds that are due. Each says when, and 30 minutes is usual. Looking often
/// also means that they are fetched soon after the computer slept, which stops timers.
const LOOK: Duration = Duration::from_secs(60);
/// How many feeds that are not due are asked when no other could be reached, to find out whether this
/// computer is offline.
const PROBES: usize = 3;
/// How often the UI hears of new articles during a refresh.
const TELL: Duration = Duration::from_secs(3);
/// How often to delete old images.
const CLEAN: SignedDuration = SignedDuration::from_hours(24);

/// Which feeds to fetch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Due,
    /// The user asked.
    All,
}

/// When each feed was last fetched. A refresh holds it, so one runs at a time. Adding a feed that is
/// already there holds it too.
#[derive(Default)]
pub struct Refreshes(Mutex<HashMap<Uuid, Instant>>);

impl Refreshes {
    /// Keeps refreshes from starting, unless one runs.
    pub fn try_start(&self) -> Option<impl Drop + '_> {
        self.0.try_lock().ok()
    }

    /// Waits for the refresh that runs, and keeps others from starting while the result lives.
    pub async fn wait(&self) -> impl Drop + '_ {
        self.0.lock().await
    }
}

/// What came of fetching a feed.
struct Fetched {
    feed: Uuid,
    reached: bool,
}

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
    /// Refreshes feeds, closes the day on which that began, and tells the UI. A feed that fails keeps
    /// its error for the list of feeds.
    pub async fn refresh(&self, which: Which) -> Result<(), ErrorCode> {
        let asked = Instant::now();
        let mut last = self.refreshes.0.lock().await;
        let now = Timestamp::now();
        let day = local_day(now);
        let (mut due, mut others) = (Vec::new(), Vec::new());
        for feed in self.store.feeds()? {
            // A state that cannot be read must not keep a feed from being fetched.
            let state = self.store.fetch_state(feed.id).unwrap_or_default();
            // Another refresh may have fetched it while this one waited.
            let is_fresh = last.get(&feed.id).is_some_and(|at| *at >= asked);
            if is_fresh || pipeline::is_paused(&state, now) {
                continue;
            }
            if which == Which::All || pipeline::is_due(&state, now) {
                due.push(feed.id);
            } else if state.last_error.is_none() && others.len() < PROBES {
                others.push(feed.id);
            }
        }
        if due.is_empty() {
            // They are all up to date, which counts as refreshed.
            return Ok(self.store.close_day(day)?);
        }
        let started = Instant::now();
        let is_offline = |fetched: &[Fetched]| !fetched.iter().any(|feed| feed.reached);
        let mut fetched = self.fetch(due).await;
        if is_offline(&fetched) {
            fetched.extend(self.fetch(others).await);
            if is_offline(&fetched) {
                for Fetched { feed, .. } in &fetched {
                    // A feed that was removed meanwhile has no state to mend.
                    let _ = pipeline::forgive_failure(*feed, &self.store);
                }
            }
        }
        last.extend(fetched.iter().map(|fetched| (fetched.feed, started)));
        drop(last);
        let closed = self.store.close_day(day);
        self.changed();
        Ok(closed?)
    }

    /// Fetches feeds, and tells the UI of new articles meanwhile, because one feed can take long.
    async fn fetch(&self, feeds: Vec<Uuid>) -> Vec<Fetched> {
        let news = Arc::new(AtomicBool::new(false));
        let fetching = for_each(feeds, |feed| {
            let (fetcher, store, news) = (self.fetcher.clone(), self.store.clone(), news.clone());
            async move {
                // The store keeps the error.
                let refreshed = pipeline::refresh(feed, &fetcher, &store).await;
                if refreshed
                    .as_ref()
                    .is_ok_and(|new| new.created + new.updated > 0)
                {
                    news.store(true, Ordering::Relaxed);
                }
                let reached = pipeline::was_reached(&refreshed);
                Fetched { feed, reached }
            }
        });
        let telling = async {
            loop {
                sleep(TELL).await;
                if news.swap(false, Ordering::Relaxed) {
                    self.changed();
                }
            }
        };
        tokio::select! {
            fetched = fetching => fetched,
            () = telling => unreachable!("it never ends"),
        }
    }
}

/// Works on every item, a few at once, and gives the results. One that panics stops no other.
async fn for_each<I, F>(items: Vec<I>, work: impl Fn(I) -> F) -> Vec<F::Output>
where
    F: Future<Output: Send> + Send + 'static,
{
    let places = Arc::new(Semaphore::new(AT_ONCE));
    let mut tasks = JoinSet::new();
    for item in items {
        let (places, work) = (places.clone(), work(item));
        tasks.spawn(async move {
            let _place = places.acquire().await;
            work.await
        });
    }
    let mut results = Vec::new();
    while let Some(result) = tasks.join_next().await {
        results.extend(result);
    }
    results
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[tokio::test]
    async fn six_at_once_and_a_panic_stops_no_other() {
        let feeds: Vec<_> = (0..20).map(Uuid::from_u128).collect();
        let (running, most, done) =
            <(Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>)>::default();
        for_each(feeds, |feed: Uuid| {
            let (running, most, done) = (running.clone(), most.clone(), done.clone());
            async move {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                sleep(Duration::from_millis(20)).await;
                running.fetch_sub(1, Ordering::SeqCst);
                assert!(!feed.as_u128().is_multiple_of(5), "a panic on purpose");
                done.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;
        assert_eq!(most.load(Ordering::SeqCst), 6);
        assert_eq!(done.load(Ordering::SeqCst), 16);
    }
}
