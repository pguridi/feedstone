//! Does the work that saving leaves behind: old articles are put in their stories, and indexed for
//! the search, in small steps that keep the store free for the user.

use std::{mem, sync::Arc, time::Duration};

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
    /// Whether some articles may not be in their story or found yet. It is so until the first look.
    is_behind: bool,
}

impl Default for CatchUp {
    fn default() -> Self {
        CatchUp {
            is_running: false,
            again: false,
            is_behind: true,
        }
    }
}

impl Backend {
    /// Looks for such work, and tells the UI once when all is done: after the first look, which may have
    /// changed the lists, and after any that took several steps. One task does it all: another call
    /// only makes it go on.
    pub fn catch_up(self: &Arc<Self>) {
        let mut state = lock(&self.catch_up);
        if state.is_running {
            state.again = true;
            return;
        }
        state.is_running = true;
        let this = self.clone();
        spawn(async move {
            while !this.take_step().await {
                sleep(PAUSE).await;
            }
        });
    }

    /// Whether it was the last one. After a failure the next call tries again.
    async fn take_step(self: &Arc<Self>) -> bool {
        let backend = self.clone();
        let step = spawn_blocking(move || backend.store.catch_up(STEP)).await;
        let is_left = step.ok().and_then(Result::ok);
        let mut state = lock(&self.catch_up);
        let was_behind = mem::replace(&mut state.is_behind, is_left != Some(false));
        if is_left == Some(true) || mem::take(&mut state.again) {
            state.is_behind |= was_behind;
            return false;
        }
        state.is_running = false;
        let is_over = was_behind && !state.is_behind;
        drop(state);
        if is_over {
            self.changed();
        }
        true
    }

    /// Whether a search may miss articles. If so, the UI hears when that is over.
    pub fn is_indexing(&self) -> bool {
        lock(&self.catch_up).is_behind
    }
}
