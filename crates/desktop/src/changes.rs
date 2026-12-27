//! Tells the UI that articles or feeds changed, with one event that says nothing else.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::window::is_shown;

/// Whether something changed while the window was hidden.
#[derive(Default)]
pub struct Missed(AtomicBool);

/// The UI loads Home again when it hears this, and Home picks articles for the day. So a hidden
/// window hears it only when it is shown, or picks would be used up unseen.
pub fn tell<R: Runtime>(app: &AppHandle<R>) {
    if is_shown(app) {
        send(app);
    } else {
        app.state::<Missed>().0.store(true, Ordering::Relaxed);
    }
}

/// The window has the focus, so it is shown.
pub fn shown<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<Missed>().0.swap(false, Ordering::Relaxed) {
        send(app);
    }
}

fn send<R: Runtime>(app: &AppHandle<R>) {
    // It fails only when the app is closing.
    let _ = app.emit("articles-changed", ());
}
