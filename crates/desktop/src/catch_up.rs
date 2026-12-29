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
            // Only now it is known whose pictures the articles of an older version may show.
            self.fetch_pictures();
        }
        true
    }

    /// Whether a search may miss articles. If so, the UI hears when that is over.
    pub fn is_indexing(&self) -> bool {
        lock(&self.catch_up).is_behind
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use feedstone_core::{fetch::Fetcher, store::Store};
    use uuid::Uuid;

    use super::*;
    use crate::dialogs::Nobody;

    /// Such work can come after the last look of the store and before its end.
    #[test]
    fn work_that_comes_meanwhile_gets_a_look_of_its_own() {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        let backend = Arc::new(Backend::new(
            Arc::new(Store::open(&folder.join("test.db")).unwrap()),
            &folder,
            Arc::new(Fetcher::new(HashSet::new())),
            Arc::new(|_| Ok(())),
            Arc::new(Nobody),
            Box::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
            }),
            std::time::Duration::ZERO,
        ));
        // As in the middle of a step.
        lock(&backend.catch_up).is_running = true;
        backend.catch_up();
        let step = || tauri::async_runtime::block_on(backend.take_step());
        assert!(!step(), "it goes on");
        assert!(backend.is_indexing());
        assert_eq!(told.load(Ordering::SeqCst), 0);
        assert!(step(), "nothing came since");
        assert!(!backend.is_indexing());
        assert_eq!(told.load(Ordering::SeqCst), 1);
        drop(backend);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
