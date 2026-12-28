//! Keeps the feeds up to date while the app is open. How a refresh works is in core.

use std::{sync::Arc, time::Duration};

pub use feedstone_core::pipeline::Which;
use jiff::{SignedDuration, Timestamp};
use tauri::{
    AppHandle, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use tokio::time::sleep;

use crate::{
    api::ErrorCode,
    backend::{Backend, backend, local_day},
};

/// How often to look for feeds that are due. Each says when, and 15 minutes is the shortest wait.
/// Looking often also means that they are fetched soon after the computer slept, which stops timers.
const LOOK: Duration = Duration::from_secs(60);
/// How often to delete old images.
const CLEAN: SignedDuration = SignedDuration::from_hours(24);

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
