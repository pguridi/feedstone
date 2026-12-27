//! The commands of the contract. They check what the UI sends, and answer with data or a code.

use tauri::{AppHandle, Runtime};

use crate::{
    api::{ArticleView, ErrorCode, FeedInfo, Home, Page, Settings},
    backend::{backend, parse_id},
    menu,
    refresh::Which,
};

type Answer<T> = Result<T, ErrorCode>;

#[tauri::command(async)]
pub fn home<R: Runtime>(app: AppHandle<R>, cursor: Option<String>) -> Answer<Home> {
    let _ = cursor;
    let latest = backend(&app)?.store.latest(100)?;
    Ok(Home {
        rest: latest.into_iter().map(Into::into).collect(),
        ..Home::default()
    })
}

#[tauri::command(async)]
pub fn saved<R: Runtime>(app: AppHandle<R>, cursor: Option<String>) -> Answer<Page> {
    let _ = cursor;
    backend(&app)?;
    Ok(Page::default())
}

#[tauri::command(async)]
pub fn more_priority<R: Runtime>(app: AppHandle<R>) -> Answer<Home> {
    home(app, None)
}

#[tauri::command]
pub async fn open_article<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<ArticleView> {
    backend(&app)?.open_article(&id).await
}

#[tauri::command(async)]
pub fn set_done<R: Runtime>(app: AppHandle<R>, id: String, done: bool) -> Answer<()> {
    let _ = (backend(&app)?, parse_id(&id)?, done);
    Err(ErrorCode::NotFound)
}

#[tauri::command(async)]
pub fn set_saved<R: Runtime>(app: AppHandle<R>, id: String, saved: bool) -> Answer<()> {
    let _ = (backend(&app)?, parse_id(&id)?, saved);
    Err(ErrorCode::NotFound)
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
    let _ = (backend(&app)?, parse_id(&id)?);
    Err(ErrorCode::NotFound)
}

#[tauri::command(async)]
pub fn restore_feed<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    let _ = (backend(&app)?, parse_id(&id)?);
    Err(ErrorCode::NotFound)
}

#[tauri::command(async)]
pub fn set_feed_important<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    important: bool,
) -> Answer<()> {
    let _ = (backend(&app)?, parse_id(&id)?, important);
    Err(ErrorCode::NotFound)
}

#[tauri::command]
pub async fn refresh<R: Runtime>(app: AppHandle<R>) -> Answer<()> {
    backend(&app)?.refresh(Which::All).await
}

#[tauri::command(async)]
pub fn settings<R: Runtime>(app: AppHandle<R>) -> Answer<Settings> {
    backend(&app)?;
    Ok(Settings::default())
}

#[tauri::command]
pub fn save_settings<R: Runtime>(app: AppHandle<R>, settings: Settings) -> Answer<Settings> {
    let settings = settings.clamped();
    menu::translate(&app, settings.language).map_err(|_| ErrorCode::Unknown)?;
    Ok(settings)
}
