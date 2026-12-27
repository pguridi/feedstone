//! The feedstone app: a window, and the short list of commands it may call.

mod api;
mod backend;
mod changes;
mod commands;
mod images;
mod menu;
mod refresh;
mod view;
mod window;

pub use backend::{Browser, Options, open_in_browser};
pub use menu::with_menu;

use std::{collections::HashSet, panic, sync::Arc};

use backend::{Connection, backend};
use feedstone_core::fetch::Fetcher;
use tauri::{App, AppHandle, Builder, Manager, Runtime, WindowEvent};

/// Builds the app without starting it, so tests can use a runtime without a screen.
pub fn build<R: Runtime>(builder: Builder<R>, options: Options) -> tauri::Result<App<R>> {
    // A new command also goes in `build.rs` and `capabilities/main.json`.
    images::serve(builder)
        .manage(Connection::new(options))
        .manage(changes::Missed::default())
        .setup(|app| {
            start(app.handle());
            Ok(window::open(app)?)
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                changes::shown(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::home,
            commands::saved,
            commands::more_priority,
            commands::open_article,
            commands::set_done,
            commands::set_saved,
            commands::open_original,
            commands::open_link,
            commands::feeds,
            commands::add_feed,
            commands::remove_feed,
            commands::restore_feed,
            commands::set_feed_important,
            commands::refresh,
            commands::settings,
            commands::save_settings,
        ])
        .build(tauri::generate_context!())
}

/// What the app does when it starts, besides opening its window. Call it on the main thread, because
/// of the menu. A database that cannot be opened does not stop it: every command then answers
/// `storage`, and the window says so.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let settings = backend(app).and_then(|backend| Ok(backend.store.settings()?));
    if let Ok(settings) = settings {
        let _ = menu::translate(app, settings.language);
    }
    refresh::start(app);
}

pub fn run() {
    // The usual message could repeat part of an article or a link.
    panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string);
        eprintln!("feedstone: a task failed at {}", place.unwrap_or_default());
    }));
    let options = Options {
        folder: None,
        // No private address is allowed.
        fetcher: Fetcher::new(HashSet::new()),
        browser: Arc::new(open_in_browser),
    };
    build(with_menu(Builder::default()), options)
        .expect("the app starts")
        .run(|_, _| {});
}
