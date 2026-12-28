//! Does the work that saving leaves behind: old articles are put in their stories, and indexed for
//! the search, in small steps that keep the store free for the user.

use std::{sync::Arc, time::Duration};

use tauri::async_runtime::{spawn, spawn_blocking};
use tokio::time::sleep;

use crate::backend::{Backend, lock};

/// How many articles a step may take.
const STEP: u32 = 50;
/// The pause between two steps.
const PAUSE: Duration = Duration::from_millis(50);

pub struct CatchUp {
    is_running: bool,
    /// Whether more work came while it runs.
    again: bool,
    /// Whether some articles may not be found yet. It is so until the first look.
    is_behind: bool,
    /// Whether the UI was told that.
    is_told: bool,
}

impl Default for CatchUp {
    fn default() -> Self {
        CatchUp {
            is_running: false,
            again: false,
            is_behind: true,
            is_told: false,
        }
    }
}

impl Backend {
    /// Looks for such work, and tells the UI once when all is done, if there was any. One task does
    /// it all: another call only makes it go on. To be called after everything that `Store::catch_up`
    /// names.
    pub fn catch_up(self: &Arc<Self>) {
        let mut state = lock(&self.catch_up);
        if state.is_running {
            state.again = true;
            return;
        }
        state.is_running = true;
        let this = self.clone();
        spawn(async move {
            let mut has_worked = false;
            loop {
                let backend = this.clone();
                let step = spawn_blocking(move || backend.store.catch_up(STEP)).await;
                // After a failure the next call tries again.
                let is_left = step.ok().and_then(Result::ok);
                if is_left == Some(true) {
                    has_worked = true;
                    lock(&this.catch_up).is_behind = true;
                    sleep(PAUSE).await;
                    continue;
                }
                let mut state = lock(&this.catch_up);
                if state.again {
                    state.again = false;
                    continue;
                }
                state.is_running = false;
                if is_left == Some(false) {
                    state.is_behind = false;
                    has_worked |= state.is_told;
                    state.is_told = false;
                }
                break;
            }
            if has_worked {
                this.changed();
            }
        });
    }

    /// Whether a search may miss articles. If so, the UI hears when that is over.
    pub fn is_indexing(&self) -> bool {
        let mut state = lock(&self.catch_up);
        state.is_told |= state.is_behind;
        state.is_behind
    }
}
