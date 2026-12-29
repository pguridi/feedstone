//! The commands of the contract. They check what the UI sends, and answer with data or a code.

use std::sync::Arc;

use feedstone_core::{
    catalogue,
    changes::Comparison,
    home::Cursor,
    pictures::MOST_IN_VIEW,
    search::Query,
    settings::{Interval, Settings},
    store::{self, Store},
};
use jiff::Timestamp;
use tauri::{AppHandle, Runtime, State};
use uuid::Uuid;

use crate::{
    ai,
    api::{
        AiError, AiJobKind, AiLimit, AiModels, AiProvider, AiStatus, ArticleView, CardPictures,
        Catalogue, Connecting, DoneAll, ErrorCode, ExportReport, FeedInfo, FeedTopic, FirstChoice,
        FirstSync, Home, ImportReport, ListId, ListPage, LookEntry, Page, Podcast, Replaced,
        Replacement, SearchPage, ServerFeeds, SyncError, SyncStatus, TakenFeeds, Topics, TreeNode,
        Unread, UpdateError, UpdateInfo, VersionInfo,
    },
    backend::{Backend, Connection, backend, local_day, parse_id, parse_list, parse_optional_id},
    changes::{self, News},
    channel::Channel,
    listening::Noted,
    login::AtLogin,
    media,
    secrets::Entered,
    tray,
    updates::Updates,
    window,
};

type Answer<T> = Result<T, ErrorCode>;

#[tauri::command(async)]
pub fn home<R: Runtime>(
    app: AppHandle<R>,
    cursor: Option<String>,
    is_behind: bool,
) -> Answer<Home> {
    let cursor = parse_cursor(cursor)?;
    // It can take long, and the user may close the window meanwhile.
    let backend = backend(&app)?;
    let now = Timestamp::now();
    let is_hidden = !window::is_shown(&app);
    if cursor.is_none() && (is_hidden || is_behind) {
        if is_hidden {
            // The UI loads it again when the window is shown.
            changes::tell(&app, News::Articles);
        }
        return Ok(backend.store.look_at_home(local_day(now))?.into());
    }
    Ok(backend.store.home(now, local_day(now), cursor)?.into())
}

#[tauri::command(async)]
pub fn saved<R: Runtime>(app: AppHandle<R>, cursor: Option<String>) -> Answer<Page> {
    let saved = backend(&app)?.store.saved(parse_cursor(cursor)?)?;
    Ok(saved.into())
}

/// Only a click asks for this, so somebody sees it.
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
pub fn article_versions<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<Vec<VersionInfo>> {
    backend(&app)?.article_versions(&id)
}

#[tauri::command(async)]
pub fn open_version<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    version: String,
) -> Answer<ArticleView> {
    backend(&app)?.open_version(&id, &version)
}

/// Without `from` or `to`, that is the text which is shown.
#[tauri::command]
pub async fn compare_versions<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    from: Option<String>,
    to: Option<String>,
) -> Answer<Comparison> {
    let versions = [from.as_deref(), to.as_deref()];
    backend(&app)?.compare_versions(&id, versions).await
}

#[tauri::command(async)]
pub fn show_newest<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    let id = parse_id(&id)?;
    backend(&app)?.change(|store| store.show_newest(id))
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
    version: Option<String>,
) -> Answer<()> {
    backend(&app)?.open_link(&article_id, version.as_deref(), link, &url)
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
    backend(&app)?.restore_feed(&id)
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
    backend(&app)?.refresh_asked().await
}

#[tauri::command(async)]
pub fn settings<R: Runtime>(app: AppHandle<R>) -> Answer<Settings> {
    Ok(backend(&app)?.store.settings()?)
}

/// The UI sends one at a time and waits for its answer, so that they are saved in order.
#[tauri::command(async)]
pub fn save_settings<R: Runtime>(app: AppHandle<R>, settings: Settings) -> Answer<Settings> {
    let backend = backend(&app)?;
    let before = backend.store.settings()?;
    let settings = backend.store.save_settings(&settings)?;
    if settings.interval != before.interval {
        // Each feed says how often it is checked.
        backend.changed();
    }
    if settings.list_pictures != before.list_pictures {
        backend.pictures_changed();
        if settings.list_pictures {
            backend.fetch_pictures();
        }
    }
    crate::apply(&app, &settings);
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

#[tauri::command(async)]
pub fn search<R: Runtime>(
    app: AppHandle<R>,
    query: String,
    cursor: Option<String>,
) -> Answer<SearchPage> {
    let backend = backend(&app)?;
    let cursor = parse_cursor(cursor)?;
    // Asked first: what is indexed meanwhile may still be missing.
    let indexing = backend.is_indexing();
    let page = match Query::parse(&query) {
        Some(query) => backend.store.search(&query, cursor)?.into(),
        None => Page::default(),
    };
    Ok(SearchPage {
        items: page.items,
        next: page.next,
        indexing,
    })
}

#[tauri::command]
pub async fn find_podcasts<R: Runtime>(app: AppHandle<R>, text: String) -> Answer<Vec<Podcast>> {
    backend(&app)?.find_podcasts(&text).await
}

#[tauri::command(async)]
pub fn catalogue<R: Runtime>(app: AppHandle<R>) -> Answer<Catalogue> {
    backend(&app)?.catalogue()
}

#[tauri::command(async)]
pub fn follow_catalogue<R: Runtime>(app: AppHandle<R>, ids: Vec<String>) -> Answer<u32> {
    backend(&app)?.follow_catalogue(&ids)
}

#[tauri::command]
pub async fn look_at_catalogue<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Answer<Vec<LookEntry>> {
    backend(&app)?.look_at_catalogue(&id).await
}

#[tauri::command]
pub async fn retry_feed<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    accept: bool,
) -> Answer<FeedInfo> {
    backend(&app)?.retry_feed(&id, accept).await
}

#[tauri::command]
pub async fn find_replacement<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Answer<Option<Replacement>> {
    backend(&app)?.find_replacement(&id).await
}

#[tauri::command]
pub async fn replace_feed<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    link: String,
) -> Answer<Replaced> {
    backend(&app)?.replace_feed(&id, &link).await
}

#[tauri::command(async)]
pub fn undo_replace<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.undo_replace(&id)
}

#[tauri::command]
pub async fn import_feeds<R: Runtime>(app: AppHandle<R>) -> Answer<Option<ImportReport>> {
    backend(&app)?.import_feeds().await
}

#[tauri::command]
pub async fn export_feeds<R: Runtime>(
    app: AppHandle<R>,
    include_private: bool,
) -> Answer<Option<ExportReport>> {
    backend(&app)?.export_feeds(include_private).await
}

#[tauri::command(async)]
pub fn open_discussion<R: Runtime>(
    app: AppHandle<R>,
    article_id: String,
    source: usize,
    url: String,
) -> Answer<()> {
    backend(&app)?.open_discussion(&article_id, source, &url)
}

#[tauri::command]
pub async fn allow_private_feed<R: Runtime>(
    app: AppHandle<R>,
    link: String,
) -> Answer<Option<FeedInfo>> {
    backend(&app)?.allow_private_feed(&link).await
}

#[tauri::command(async)]
pub fn set_feed_private<R: Runtime>(app: AppHandle<R>, id: String, is_private: bool) -> Answer<()> {
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_private(id, is_private))
}

#[tauri::command(async)]
pub fn set_feed_full_page<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    full_page: bool,
) -> Answer<()> {
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_full_page(id, full_page))
}

#[tauri::command(async)]
pub fn set_feed_interval<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    interval: Option<Interval>,
) -> Answer<()> {
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_interval(id, interval))
}

#[tauri::command(async)]
pub fn topics<R: Runtime>(app: AppHandle<R>) -> Answer<Topics> {
    Ok(backend(&app)?.store.topics()?.into())
}

/// Chooses these topics and no others.
#[tauri::command(async)]
pub fn set_topics<R: Runtime>(app: AppHandle<R>, ids: Vec<String>) -> Answer<()> {
    let ids = ids.iter().map(|id| known_topic(id));
    let ids = ids.collect::<Answer<Vec<_>>>()?;
    backend(&app)?.change(|store| store.set_topics(&ids))
}

#[tauri::command(async)]
pub fn set_feed_topic<R: Runtime>(app: AppHandle<R>, id: String, topic: FeedTopic) -> Answer<()> {
    let topic = match &topic {
        FeedTopic::Automatic => store::FeedTopic::Automatic,
        FeedTopic::None => store::FeedTopic::None,
        FeedTopic::Topic { id } => store::FeedTopic::Chosen(known_topic(id)?),
    };
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_topic(id, topic))
}

/// The ID as our list has it, and never what the UI sent.
fn known_topic(id: &str) -> Answer<&'static str> {
    let topic = catalogue::topic(id).ok_or(ErrorCode::NotAllowed)?;
    Ok(&topic.id)
}

#[tauri::command(async)]
pub fn rename_feed<R: Runtime>(app: AppHandle<R>, id: String, name: Option<String>) -> Answer<()> {
    backend(&app)?.change_feed(&id, |store, id| store.set_feed_name(id, name.as_deref()))
}

#[tauri::command(async)]
pub fn folders<R: Runtime>(app: AppHandle<R>) -> Answer<Vec<TreeNode>> {
    let tree = backend(&app)?.store.tree()?;
    Ok(tree.into_iter().map(TreeNode::from).collect())
}

#[tauri::command(async)]
pub fn create_folder<R: Runtime>(
    app: AppHandle<R>,
    parent: Option<String>,
    name: String,
) -> Answer<String> {
    let parent = parse_optional_id(parent.as_deref())?;
    let id = backend(&app)?.change(|store| store.create_folder(parent, &name))?;
    Ok(id.to_string())
}

#[tauri::command(async)]
pub fn rename_folder<R: Runtime>(app: AppHandle<R>, id: String, name: String) -> Answer<()> {
    let id = parse_id(&id)?;
    backend(&app)?.change(|store| store.rename_folder(id, &name))
}

#[tauri::command(async)]
pub fn move_node<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    folder: Option<String>,
    before: Option<String>,
) -> Answer<()> {
    let id = parse_id(&id)?;
    let folder = parse_optional_id(folder.as_deref())?;
    let before = parse_optional_id(before.as_deref())?;
    backend(&app)?.change(|store| store.move_node(id, folder, before))
}

#[tauri::command(async)]
pub fn remove_place<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    let id = parse_id(&id)?;
    backend(&app)?.change(|store| store.remove_place(id))
}

#[tauri::command(async)]
pub fn remove_folder<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.remove_folder(&id)
}

#[tauri::command(async)]
pub fn restore_folder<R: Runtime>(app: AppHandle<R>, id: String) -> Answer<()> {
    backend(&app)?.restore_folder(&id)
}

#[tauri::command(async)]
pub fn articles_in<R: Runtime>(
    app: AppHandle<R>,
    list: ListId,
    cursor: Option<String>,
) -> Answer<ListPage> {
    let (list, cursor) = (parse_list(&list)?, parse_cursor(cursor)?);
    Ok(backend(&app)?.store.articles_in(list, cursor)?.into())
}

/// The backend for a command of the sync. The app of a channel without it refuses each of them, whatever its
/// UI shows.
fn with_sync<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Backend>, SyncError> {
    if !Channel::of(app.config()).has_sync() {
        return Err(ErrorCode::NotAllowed.into());
    }
    Ok(backend(app)?)
}

#[tauri::command(async)]
pub fn sync_status<R: Runtime>(app: AppHandle<R>) -> Result<SyncStatus, SyncError> {
    with_sync(&app)?.sync_status()
}

#[tauri::command]
pub async fn connect_server<R: Runtime>(
    app: AppHandle<R>,
    address: String,
    name: String,
    password: Entered,
) -> Result<Option<Connecting>, SyncError> {
    let backend = with_sync(&app)?;
    backend.connect_server(&address, &name, password).await
}

#[tauri::command]
pub async fn disconnect_server<R: Runtime>(app: AppHandle<R>) -> Result<(), SyncError> {
    with_sync(&app)?.disconnect_server().await
}

#[tauri::command]
pub async fn compare_server<R: Runtime>(app: AppHandle<R>) -> Result<FirstSync, SyncError> {
    with_sync(&app)?.compare_server().await
}

#[tauri::command]
pub async fn choose_first_sync<R: Runtime>(
    app: AppHandle<R>,
    connection: String,
    choice: FirstChoice,
    seen: u32,
) -> Result<TakenFeeds, SyncError> {
    let backend = with_sync(&app)?;
    backend.choose_first_sync(&connection, choice, seen).await
}

#[tauri::command(async)]
pub fn server_feeds<R: Runtime>(app: AppHandle<R>) -> Result<Option<ServerFeeds>, SyncError> {
    with_sync(&app)?.server_feeds()
}

#[tauri::command(async)]
pub fn answer_gone_feeds<R: Runtime>(
    app: AppHandle<R>,
    connection: String,
    ids: Vec<String>,
    remove: bool,
) -> Result<u32, SyncError> {
    with_sync(&app)?.answer_gone_feeds(&connection, &known_ids(&ids), remove)
}

#[tauri::command(async)]
pub fn answer_new_feeds<R: Runtime>(
    app: AppHandle<R>,
    connection: String,
    ids: Vec<String>,
    let_in: bool,
) -> Result<u32, SyncError> {
    with_sync(&app)?.answer_new_feeds(&connection, &ids, let_in)
}

/// The backend for a command of the AI. An app that does not offer it refuses each of them, whatever its UI shows.
fn with_ai<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Backend>, AiError> {
    if !ai::is_offered(Channel::of(app.config())) {
        return Err(ErrorCode::NotAllowed.into());
    }
    Ok(backend(app)?)
}

#[tauri::command(async)]
pub fn ai_status<R: Runtime>(app: AppHandle<R>) -> Result<AiStatus, AiError> {
    with_ai(&app)?.ai_status()
}

#[tauri::command]
pub async fn connect_ai<R: Runtime>(
    app: AppHandle<R>,
    provider: AiProvider,
    key: Option<Entered>,
    address: Option<String>,
    replaces: Option<String>,
) -> Result<Option<Connecting>, AiError> {
    let backend = with_ai(&app)?;
    backend.connect_ai(provider, key, address, replaces).await
}

#[tauri::command]
pub async fn disconnect_ai<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), AiError> {
    with_ai(&app)?.disconnect_ai(&id).await
}

#[tauri::command]
pub async fn ai_models<R: Runtime>(app: AppHandle<R>, id: String) -> Result<AiModels, AiError> {
    with_ai(&app)?.ai_models(&id).await
}

#[tauri::command]
pub async fn test_ai<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    model: String,
) -> Result<bool, AiError> {
    with_ai(&app)?.test_ai(&id, &model).await
}

#[tauri::command]
pub async fn retry_ai<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), AiError> {
    with_ai(&app)?.retry_ai(&id).await
}

#[tauri::command]
pub async fn choose_ai_model<R: Runtime>(
    app: AppHandle<R>,
    job: AiJobKind,
    connection: String,
    model: Option<String>,
) -> Result<bool, AiError> {
    let backend = with_ai(&app)?;
    backend.choose_ai_model(job, &connection, model).await
}

#[tauri::command]
pub async fn set_ai_automatic<R: Runtime>(
    app: AppHandle<R>,
    job: AiJobKind,
    automatic: bool,
) -> Result<bool, AiError> {
    with_ai(&app)?.set_ai_automatic(job, automatic).await
}

#[tauri::command]
pub async fn set_ai_limit<R: Runtime>(app: AppHandle<R>, limit: AiLimit) -> Result<bool, AiError> {
    with_ai(&app)?.set_ai_limit(limit).await
}

#[tauri::command]
pub async fn set_feed_ai<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    allowed: bool,
) -> Result<bool, AiError> {
    with_ai(&app)?.set_feed_ai(&id, allowed).await
}

/// What these cards show now, without loading a list again. An ID that names none is left out.
#[tauri::command(async)]
pub fn pictures<R: Runtime>(
    app: AppHandle<R>,
    article_ids: Vec<String>,
) -> Answer<Vec<CardPictures>> {
    let cards = backend(&app)?
        .store
        .card_pictures(&known_ids(&article_ids))?;
    Ok(cards.into_iter().map(CardPictures::from).collect())
}

/// The same for the cards on the screen, from top to bottom, whose thumbnails are fetched now. A script in the UI may
/// name anything as often as it wants: only the first 50 count, and core has limits for a minute and a day.
#[tauri::command(async)]
pub fn pictures_in_view<R: Runtime>(
    app: AppHandle<R>,
    article_ids: Vec<String>,
) -> Answer<Vec<CardPictures>> {
    let ids = &article_ids[..article_ids.len().min(MOST_IN_VIEW)];
    let cards = backend(&app)?.see(&known_ids(ids))?;
    Ok(cards.into_iter().map(CardPictures::from).collect())
}

/// Without what is no ID.
fn known_ids(ids: &[String]) -> Vec<Uuid> {
    ids.iter().flat_map(|id| parse_id(id)).collect()
}

#[tauri::command(async)]
pub fn done_all<R: Runtime>(
    app: AppHandle<R>,
    list: ListId,
    moment: Option<String>,
) -> Answer<DoneAll> {
    let list = parse_list(&list)?;
    // Never all of it instead, or it would close what the user did not see.
    let seen = moment.map(|moment| moment.parse()).transpose()?;
    let (at, count) = backend(&app)?.change(|store| store.done_all(list, seen))?;
    let at = at.to_string();
    Ok(DoneAll { at, count })
}

#[tauri::command(async)]
pub fn undo_done_all<R: Runtime>(app: AppHandle<R>, at: String) -> Answer<()> {
    let at = at.parse().map_err(|_| ErrorCode::NotFound)?;
    backend(&app)?.change(|store| store.undo_done_all(at))
}

/// The player gives fractions of seconds. Below none it counts as none.
#[tauri::command(async)]
pub fn save_position<R: Runtime>(
    app: AppHandle<R>,
    noted: State<Noted>,
    article_id: String,
    seconds: f64,
) -> Answer<()> {
    let (article, seconds) = (parse_id(&article_id)?, seconds as u32);
    let backend = backend(&app)?;
    Ok(noted.save((article, seconds), || {
        backend.store.set_position(article, seconds)
    })?)
}

/// The same, but written only when the app ends. The player tells it each second.
#[tauri::command(async)]
pub fn note_position(noted: State<Noted>, article_id: String, seconds: f64) -> Answer<()> {
    noted.note((parse_id(&article_id)?, seconds as u32));
    Ok(())
}

/// Why an episode, sound or video does not play.
#[tauri::command(async)]
pub fn media_problem(
    connection: State<Connection>,
    article_id: String,
    item: String,
    hash: String,
) -> Answer<Option<ErrorCode>> {
    media::problem(&connection.media, &article_id, &item, &hash)
}

/// For "Pause" in the menu of the icon.
#[tauri::command(async)]
pub fn set_playing<R: Runtime>(app: AppHandle<R>, playing: bool) {
    tray::set_playing(&app, playing);
}

/// Whether the app opens when the user logs in. `not_allowed` where it cannot.
#[tauri::command(async)]
pub fn launch_at_login(login: State<AtLogin>) -> Answer<bool> {
    login.is_on()
}

/// Answers with what is true afterwards.
#[tauri::command(async)]
pub fn set_launch_at_login(login: State<AtLogin>, on: bool) -> Answer<bool> {
    login.set(on)
}

/// The UI counts with the numbers of JavaScript, which are exact only up to here.
const MAX_LOAD: u64 = (1 << 53) - 1;

/// The player closed the source with this number, and all before it.
#[tauri::command(async)]
pub fn close_media(connection: State<Connection>, load: u64) -> Answer<()> {
    if load > MAX_LOAD {
        return Err(ErrorCode::NotFound);
    }
    connection.media.close(load);
    Ok(())
}

/// The number for a new source of a player. Only a number from here opens a file.
#[tauri::command(async)]
pub fn next_media_load(connection: State<Connection>) -> u64 {
    connection.media.next_load()
}
