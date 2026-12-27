//! The feedstone app: a window, and the short list of commands it may call.

mod api;
mod backend;
mod images;
mod menu;
mod view;
mod window;

pub use backend::Backend;
pub use menu::with_menu;

use api::{ArticleView, ErrorCode, FeedInfo, Home, Page, Settings};
use tauri::{App, AppHandle, Builder, Runtime};

/// Builds the app without starting it, so tests can use a runtime without a screen.
pub fn build<R: Runtime>(builder: Builder<R>) -> tauri::Result<App<R>> {
    // A new command also goes in `build.rs` and `capabilities/main.json`.
    images::serve(builder)
        .setup(|app| Ok(window::open(app)?))
        .invoke_handler(tauri::generate_handler![
            home,
            saved,
            more_priority,
            open_article,
            set_done,
            set_saved,
            open_original,
            open_link,
            feeds,
            add_feed,
            remove_feed,
            restore_feed,
            set_feed_important,
            refresh,
            settings,
            save_settings,
        ])
        .build(tauri::generate_context!())
}

pub fn run() {
    build(with_menu(Builder::default()))
        .expect("the app starts")
        .run(|_, _| {});
}

// Placeholders with the final names, arguments and results. They store nothing: phase 1b, task 5
// replaces them.

#[tauri::command]
fn home(_cursor: Option<String>) -> Result<Home, ErrorCode> {
    Ok(Home::default())
}

#[tauri::command]
fn saved(_cursor: Option<String>) -> Result<Page, ErrorCode> {
    Ok(Page::default())
}

#[tauri::command]
fn more_priority() -> Result<Home, ErrorCode> {
    Ok(Home::default())
}

#[tauri::command]
fn open_article(_id: String) -> Result<ArticleView, ErrorCode> {
    Err(ErrorCode::NotFound)
}

#[tauri::command]
fn set_done(_id: String, _done: bool) -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn set_saved(_id: String, _saved: bool) -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn open_original(_id: String) -> Result<(), ErrorCode> {
    Err(ErrorCode::NotFound)
}

#[tauri::command]
fn open_link(_article_id: String, _link: u32) -> Result<(), ErrorCode> {
    Err(ErrorCode::NotFound)
}

#[tauri::command]
fn feeds() -> Result<Vec<FeedInfo>, ErrorCode> {
    Ok(Vec::new())
}

#[tauri::command]
fn add_feed(_link: String) -> Result<FeedInfo, ErrorCode> {
    Err(ErrorCode::Storage)
}

#[tauri::command]
fn remove_feed(_id: String) -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn restore_feed(_id: String) -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn set_feed_important(_id: String, _important: bool) -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn refresh() -> Result<(), ErrorCode> {
    Ok(())
}

#[tauri::command]
fn settings() -> Result<Settings, ErrorCode> {
    Ok(Settings::default())
}

#[tauri::command]
fn save_settings<R: Runtime>(app: AppHandle<R>, settings: Settings) -> Result<Settings, ErrorCode> {
    let settings = settings.clamped();
    menu::translate(&app, settings.language).map_err(|_| ErrorCode::Unknown)?;
    Ok(settings)
}
