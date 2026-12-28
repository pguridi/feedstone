//! The commands of the contract. They check what the UI sends, and answer with data or a code.

use feedstone_core::{
    home::Cursor,
    settings::{Interval, ReadingLanguage, Settings},
    store::Store,
};
use jiff::Timestamp;
use tauri::{AppHandle, Runtime, State};

use crate::{
    api::{
        ArticleView, DoneAll, ErrorCode, ExportReport, FeedInfo, Home, ImportReport, ListId,
        ListPage, Page, Podcast, SearchPage, StarterTopic, TreeNode, Unread, UpdateError,
        UpdateInfo,
    },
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

#[tauri::command(async)]
pub fn unread<R: Runtime>(app: AppHandle<R>) -> Answer<Unread> {
    Ok(backend(&app)?.store.unread()?.into())
}

// These are part of the contract, but not built yet.

/// Takes the arguments of such a command, so that their names and types hold already.
fn not_yet<T>(_arguments: impl Sized) -> Answer<T> {
    Err(ErrorCode::Unknown)
}

#[tauri::command(async)]
pub fn search(query: String, cursor: Option<String>) -> Answer<SearchPage> {
    not_yet((query, cursor))
}

#[tauri::command(async)]
pub fn find_podcasts(text: String) -> Answer<Vec<Podcast>> {
    not_yet(text)
}

#[tauri::command(async)]
pub fn starter_topics() -> Answer<Vec<StarterTopic>> {
    not_yet(())
}

#[tauri::command(async)]
pub fn add_starter(topics: Vec<String>, languages: Vec<ReadingLanguage>) -> Answer<u32> {
    not_yet((topics, languages))
}

#[tauri::command(async)]
pub fn import_feeds() -> Answer<Option<ImportReport>> {
    not_yet(())
}

#[tauri::command(async)]
pub fn export_feeds(include_private: bool) -> Answer<Option<ExportReport>> {
    not_yet(include_private)
}

#[tauri::command(async)]
pub fn open_discussion(article_id: String, source: usize, url: String) -> Answer<()> {
    not_yet((article_id, source, url))
}

#[tauri::command(async)]
pub fn allow_private_feed(link: String) -> Answer<Option<FeedInfo>> {
    not_yet(link)
}

#[tauri::command(async)]
pub fn set_feed_private(id: String, is_private: bool) -> Answer<()> {
    not_yet((id, is_private))
}

#[tauri::command(async)]
pub fn set_feed_full_page(id: String, full_page: bool) -> Answer<()> {
    not_yet((id, full_page))
}

#[tauri::command(async)]
pub fn set_feed_interval(id: String, interval: Option<Interval>) -> Answer<()> {
    not_yet((id, interval))
}

#[tauri::command(async)]
pub fn folders() -> Answer<Vec<TreeNode>> {
    not_yet(())
}

#[tauri::command(async)]
pub fn create_folder(parent: Option<String>, name: String) -> Answer<String> {
    not_yet((parent, name))
}

#[tauri::command(async)]
pub fn rename_folder(id: String, name: String) -> Answer<()> {
    not_yet((id, name))
}

#[tauri::command(async)]
pub fn move_node(id: String, folder: Option<String>, before: Option<String>) -> Answer<()> {
    not_yet((id, folder, before))
}

#[tauri::command(async)]
pub fn remove_place(id: String) -> Answer<()> {
    not_yet(id)
}

#[tauri::command(async)]
pub fn remove_folder(id: String) -> Answer<()> {
    not_yet(id)
}

#[tauri::command(async)]
pub fn restore_folder(id: String) -> Answer<()> {
    not_yet(id)
}

#[tauri::command(async)]
pub fn articles_in(list: ListId, cursor: Option<String>) -> Answer<ListPage> {
    not_yet((list, cursor))
}

#[tauri::command(async)]
pub fn done_all(list: ListId, moment: Option<String>) -> Answer<DoneAll> {
    not_yet((list, moment))
}

#[tauri::command(async)]
pub fn undo_done_all(at: String) -> Answer<()> {
    not_yet(at)
}

#[tauri::command(async)]
pub fn rename_feed(id: String, name: Option<String>) -> Answer<()> {
    not_yet((id, name))
}
