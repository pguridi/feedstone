//! Tells the UI that something changed, with events that say nothing else.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::window::is_shown;

/// What changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// Articles or feeds. The UI loads what it shows again, and Home picks articles for the day.
    Articles,
    /// Only icons or thumbnails. The UI puts them into what it shows, and nothing moves.
    Pictures,
    /// Only thumbnails of cards in view, or of some that were a moment before.
    InView,
}

impl News {
    const ALL: [News; 3] = [News::Articles, News::Pictures, News::InView];

    fn event(self) -> &'static str {
        match self {
            News::Articles => "articles-changed",
            News::Pictures => "pictures-changed",
            News::InView => "in-view-changed",
        }
    }
}

/// What changed while the window was hidden.
#[derive(Default)]
pub struct Missed([AtomicBool; News::ALL.len()]);

/// A hidden window hears it only when it is shown: Home would use up its picks unseen, and nobody needs
/// the work.
pub fn tell<R: Runtime>(app: &AppHandle<R>, news: News) {
    // Noted before looking, or a change could get lost while the window is being shown.
    app.state::<Missed>().0[news as usize].store(true, Ordering::SeqCst);
    if is_shown(app) {
        shown(app);
    }
}

/// The window is shown again, or has the focus.
pub fn shown<R: Runtime>(app: &AppHandle<R>) {
    for news in News::ALL {
        if app.state::<Missed>().0[news as usize].swap(false, Ordering::SeqCst) {
            // It fails only when the app is closing.
            let _ = app.emit(news.event(), ());
        }
    }
}
