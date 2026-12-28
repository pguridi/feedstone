//! The commands of the contract. They check what the UI sends, and answer with data or a code.

use feedstone_core::{home::Cursor, settings::Settings, store::Store};
use jiff::Timestamp;
use tauri::{AppHandle, Runtime, State};

use crate::{
    api::{ArticleView, ErrorCode, FeedInfo, Home, Page, UpdateError, UpdateInfo},
    backend::{backend, local_day, parse_id},
    menu,
    refresh::Which,
    updates::Updates,
};

type Answer<T> = Result<T, ErrorCode>;

#[tauri::command(async)]
pub fn home<R: Runtime>(app: AppHandle<R>, cursor: Option<String>) -> Answer<Home> {
    let now = Timestamp::now();
    let home = backend(&app)?
        .store
        .home(now, local_day(now), parse_cursor(cursor)?)?;
    Ok(home.into())
}

#[tauri::command(async)]
pub fn saved<R: Runtime>(app: AppHandle<R>, cursor: Option<String>) -> Answer<Page> {
    let saved = backend(&app)?.store.saved(parse_cursor(cursor)?)?;
    Ok(saved.into())
}

#[tauri::command(async)]
pub fn more_priority<R: Runtime>(app: AppHandle<R>) -> Answer<Home> {
    let now = Timestamp::now();
    let home = backend(&app)?.store.more_priority(now, local_day(now))?;
    Ok(home.into())
}

fn parse_cursor(cursor: Option<String>) -> Answer<Option<Cursor>> {
    Ok(cursor.map(|cursor| cursor.parse()).transpose()?)
}

#[tauri::command]
pub async fn open_article<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    asked: bool,
) -> Answer<ArticleView> {
    backend(&app)?.open_article(&id, asked).await
}

#[tauri::command(async)]
pub fn set_done<R: Runtime>(app: AppHandle<R>, id: String, done: bool) -> Answer<()> {
    Ok(backend(&app)?.store.set_done(parse_id(&id)?, done)?)
}

#[tauri::command(async)]
pub fn set_saved<R: Runtime>(app: AppHandle<R>, id: String, saved: bool) -> Answer<()> {
    Ok(backend(&app)?.store.set_saved(parse_id(&id)?, saved)?)
}

#[tauri::command(async)]
pub fn open_original<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.open_original(&id)
}

#[tauri::command(async)]
pub fn open_link<R: Runtime>(
    app: AppHandle<R>,
    article_id: String,
    link: usize,
    url: String,
) -> Answer<()> {
    backend(&app)?.open_link(&article_id, link, &url)
}

#[tauri::command(async)]
pub fn feeds<R: Runtime>(app: AppHandle<R>) -> Answer<Vec<FeedInfo>> {
    backend(&app)?.feeds()
}

#[tauri::command]
pub async fn add_feed<R: Runtime>(app: AppHandle<R>, link: String) -> Answer<FeedInfo> {
    backend(&app)?.add_feed(&link).await
}

#[tauri::command(async)]
pub fn remove_feed<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.change_feed(&id, Store::remove_feed)
}

#[tauri::command(async)]
pub fn restore_feed<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.change_feed(&id, Store::restore_feed)
}

#[tauri::command(async)]
pub fn set_feed_important<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    important: bool,
) -> Answer<()> {
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_important(id, important))
}

#[tauri::command]
pub async fn refresh<R: Runtime>(app: AppHandle<R>) -> Answer<()> {
    backend(&app)?.refresh(Which::All).await
}

#[tauri::command(async)]
pub fn settings<R: Runtime>(app: AppHandle<R>) -> Answer<Settings> {
    Ok(backend(&app)?.store.settings()?)
}

/// Runs on the main thread, unlike the others, so that settings are saved in the order they were
/// sent. It is quick, and the menu can only change there.
#[tauri::command]
pub fn save_settings<R: Runtime>(app: AppHandle<R>, settings: Settings) -> Answer<Settings> {
    let settings = backend(&app)?.store.save_settings(&settings)?;
    // They are saved, whatever happens to the menu.
    let _ = menu::translate(&app, settings.language);
    Ok(settings)
}

#[tauri::command(async)]
pub fn update_info<R: Runtime>(app: AppHandle<R>, updates: State<Updates>) -> UpdateInfo {
    updates.info(&app)
}

/// The user asked, so it answers how that went.
#[tauri::command]
pub async fn check_for_updates<R: Runtime>(
    app: AppHandle<R>,
    updates: State<'_, Updates>,
) -> Result<UpdateInfo, UpdateError> {
    updates.check(&app).await?;
    Ok(updates.info(&app))
}

/// Answers only when it fails.
#[tauri::command]
pub async fn restart_to_update<R: Runtime>(
    app: AppHandle<R>,
    updates: State<'_, Updates>,
) -> Result<(), UpdateError> {
    updates.restart(&app).await
}
