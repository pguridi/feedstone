//! What the commands and the image scheme work with, once the store is open.

use std::{
    collections::HashMap,
    fs::DirBuilder,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use feedstone_core::{
    ai::{
        self,
        gate::{Clock, Gate},
    },
    fetch::{Fetcher, is_web},
    images::{Image, Images},
    media::{Item, Key, Media},
    pictures::{FileKey, Pictures},
    pipeline::{Pace, Refresher, load_full, needs_page},
    sources::Sources,
    store::{
        Article, CardPictures, ContentSource, ListId, RemovedFolder, Store, StoreError, ai::Moment,
    },
    sync::connect::Connections,
};
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use tauri::{
    AppHandle, Manager, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use url::Url;
use uuid::Uuid;

use crate::{
    api::{self, ArticleView, ErrorCode, FeedInfo, LookEntry, PageError},
    catch_up::CatchUp,
    changes::{self, News},
    dialogs::{Dialogs, Native, Patient, Question, Rest},
    images::hash_of,
    login::Login,
    podcasts,
    refresh::Clicks,
    replace::{Looks, Replacing},
    secrets::SecretStore,
    updates::UpdateOptions,
    versions::Comparing,
    view::{Addresses, discussion, original},
    window,
};

/// Opens an address outside the app.
pub type Browser = Arc<dyn Fn(&Url) -> io::Result<()> + Send + Sync>;

/// What the app is built with.
pub struct Options {
    /// Where the app keeps its data. `None` is the folder that the system gives to the app.
    pub folder: Option<PathBuf>,
    pub fetcher: Fetcher,
    /// Normally [`open_in_browser`].
    pub browser: Browser,
    /// `None` is those of the system. A test must have its own: nobody may be there to close them.
    pub dialogs: Option<Arc<dyn Dialogs>>,
    /// Where passwords are kept. A test must have its own: that of the system belongs to whoever uses this
    /// computer.
    pub secrets: SecretStore,
    pub updates: UpdateOptions,
    /// How the app opens at login. `None` where it cannot: only the real app has the one of the system.
    pub login: Option<Arc<dyn Login>>,
    /// Whether it starts without a window.
    pub is_hidden: bool,
    /// The least time between two refreshes that the user asks for. Fixed in the real app: nothing
    /// that the user or the UI can change.
    pub refresh_wait: Duration,
}

/// Opens the store when it is first needed. After a failure the next command tries again, and the
/// file stays as it is.
pub struct Connection {
    folder: Option<PathBuf>,
    fetcher: Arc<Fetcher>,
    browser: Browser,
    dialogs: Option<Arc<dyn Dialogs>>,
    secrets: SecretStore,
    refresh_wait: Duration,
    /// It needs no store, so what plays goes on whatever happens to that.
    pub media: Arc<Media>,
    backend: Mutex<Option<Arc<Backend>>>,
}

impl Connection {
    pub fn new(
        folder: Option<PathBuf>,
        fetcher: Fetcher,
        browser: Browser,
        dialogs: Option<Arc<dyn Dialogs>>,
        secrets: SecretStore,
        refresh_wait: Duration,
    ) -> Self {
        let fetcher = Arc::new(fetcher);
        Connection {
            folder,
            media: Arc::new(Media::new(fetcher.clone())),
            fetcher,
            browser,
            dialogs,
            secrets,
            refresh_wait,
            backend: Mutex::new(None),
        }
    }

    fn folder<R: Runtime>(&self, app: &AppHandle<R>) -> Result<PathBuf, ErrorCode> {
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => app.path().app_data_dir().map_err(|_| ErrorCode::Storage)?,
        };
        create_private(&folder).map_err(|_| ErrorCode::Storage)?;
        Ok(folder)
    }

    fn open<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Arc<Backend>, ErrorCode> {
        let mut backend = lock(&self.backend);
        if let Some(backend) = &*backend {
            return Ok(backend.clone());
        }
        let folder = self.folder(app)?;
        let store = Arc::new(Store::open(&folder.join("feedstone.db"))?);
        let dialogs = self.dialogs.clone();
        let dialogs = dialogs.unwrap_or_else(|| Arc::new(Native(app.clone())));
        let app = app.clone();
        let opened = Arc::new(Backend::new(
            store,
            &folder,
            self.fetcher.clone(),
            System {
                browser: self.browser.clone(),
                dialogs: Arc::new(OverWindow {
                    app: app.clone(),
                    dialogs,
                }),
                secrets: self.secrets.clone(),
            },
            Box::new(move |news| changes::tell(&app, news)),
            self.refresh_wait,
        ));
        *backend = Some(opened.clone());
        Ok(opened)
    }
}

/// The dialogs, each over a window that the user can see. They asked for it, and may have closed the
/// window before it came.
struct OverWindow<R: Runtime> {
    app: AppHandle<R>,
    dialogs: Arc<dyn Dialogs>,
}

impl<R: Runtime> OverWindow<R> {
    fn ask<T>(&self, ask: impl FnOnce(&dyn Dialogs) -> T) -> T {
        let _open = window::keep_for_dialog(&self.app);
        ask(&*self.dialogs)
    }
}

impl<R: Runtime> Dialogs for OverWindow<R> {
    fn pick_opml(&self) -> Option<PathBuf> {
        self.ask(|dialogs| dialogs.pick_opml())
    }

    fn save_opml(&self) -> Option<PathBuf> {
        self.ask(|dialogs| dialogs.save_opml())
    }

    fn confirm(&self, question: Question) -> bool {
        self.ask(|dialogs| dialogs.confirm(question))
    }
}

/// The folder with the data of the app, which exists then.
pub fn data_folder<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, ErrorCode> {
    app.state::<Connection>().folder(app)
}

/// The backend of an app, or `storage` when its data cannot be opened.
pub fn backend<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Backend>, ErrorCode> {
    app.state::<Connection>().open(app)
}

/// Creates a folder that only the user can read, unless it exists.
fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// A panic elsewhere left the value whole: each change is one step.
pub fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Backend {
    pub(crate) store: Arc<Store>,
    pub(crate) fetcher: Arc<Fetcher>,
    pub(crate) refresher: Refresher,
    /// Shared by everything that asks for feeds or pages.
    pace: Arc<Pace>,
    images: Images,
    /// The icons of feeds and the thumbnails of articles.
    pictures: Arc<Pictures>,
    browser: Browser,
    pub(crate) dialogs: Patient,
    pub(crate) secrets: SecretStore,
    pub(crate) sync: Arc<Connections>,
    pub(crate) ai: Arc<ai::connect::Connections>,
    /// For deleting passwords and keys, and for reading keys again: macOS can ask each time.
    pub(crate) touching_secrets: Rest,
    /// Held while a dialog is open.
    pub(crate) asking: tokio::sync::Mutex<()>,
    pub(crate) catch_up: Mutex<CatchUp>,
    /// The folders that were removed since the start, for Undo.
    removed: Mutex<HashMap<Uuid, RemovedFolder>>,
    news: Box<dyn Fn(News) + Send + Sync>,
    pub(crate) clicks: Mutex<Clicks>,
    pub(crate) looks: Looks<&'static str, Vec<LookEntry>>,
    pub(crate) replacing: Replacing,
    pub(crate) comparing: Comparing,
    /// Why the page of an article could not be loaded, or `None` while it loads. Without the pages
    /// that arrived.
    pages: Mutex<HashMap<Uuid, Option<PageError>>>,
}

/// What the app does through the system, or through a test instead of it.
pub struct System {
    pub browser: Browser,
    pub dialogs: Arc<dyn Dialogs>,
    pub secrets: SecretStore,
}

#[cfg(test)]
impl System {
    /// Opens nothing, refuses everything and forgets its secrets.
    pub fn nobody() -> System {
        System {
            browser: Arc::new(|_| Ok(())),
            dialogs: Arc::new(crate::dialogs::Nobody),
            secrets: SecretStore::in_memory(),
        }
    }
}

impl Backend {
    pub fn new(
        store: Arc<Store>,
        folder: &Path,
        fetcher: Arc<Fetcher>,
        system: System,
        news: Box<dyn Fn(News) + Send + Sync>,
        refresh_wait: Duration,
    ) -> Self {
        let pace = Arc::new(Pace::new());
        let sources = Arc::new(Sources::built_in());
        let pictures = Pictures::new(
            folder.join("pictures"),
            store.clone(),
            fetcher.clone(),
            pace.clone(),
        );
        let gate = Arc::new(Gate::new(store.clone(), Box::new(LocalClock)));
        Backend {
            pictures: Arc::new(pictures),
            refresher: Refresher::new(store.clone(), fetcher.clone(), sources, pace.clone()),
            images: Images::new(folder.join("images"), store.clone(), fetcher.clone()),
            sync: Arc::new(Connections::new(store.clone())),
            ai: Arc::new(ai::connect::Connections::new(store.clone(), gate)),
            touching_secrets: Rest::default(),
            store,
            fetcher,
            pace,
            browser: system.browser,
            dialogs: Patient::new(system.dialogs),
            secrets: system.secrets,
            asking: Default::default(),
            catch_up: Mutex::default(),
            removed: Mutex::default(),
            news,
            clicks: Mutex::new(Clicks::new(refresh_wait)),
            looks: Looks::default(),
            replacing: Replacing::default(),
            comparing: Comparing::default(),
            pages: Mutex::default(),
        }
    }

    /// Tells the UI that articles or feeds changed.
    pub fn changed(&self) {
        (self.news)(News::Articles);
    }

    /// Tells the UI that icons or thumbnails changed, and nothing else.
    pub(crate) fn pictures_changed(&self) {
        (self.news)(News::Pictures);
    }

    /// To be called after what `Store::catch_up` names.
    pub(crate) fn wrote(self: &Arc<Self>) {
        self.changed();
        self.catch_up();
    }

    /// Like `wrote`, when feeds or a page came that may have pictures.
    pub(crate) fn brought(self: &Arc<Self>) {
        self.wrote();
        self.fetch_pictures();
    }

    /// Fetches the icons and thumbnails that are missing, in a task of its own. The UI hears of them now and
    /// then. While it runs, another call only makes it go on. After an error the next call tries again.
    pub(crate) fn fetch_pictures(self: &Arc<Self>) {
        let this = self.clone();
        spawn(async move {
            let _ = this.pictures.work(|| this.pictures_changed()).await;
        });
    }

    /// What these cards show now. The user looks at them, so the thumbnails that they lack are fetched before all
    /// else, and the UI hears of each soon. What was in view before is forgotten.
    pub fn see(self: &Arc<Self>, cards: &[Uuid]) -> Result<Vec<CardPictures>, ErrorCode> {
        // Before the answer is read, so that nothing can arrive between the two unheard.
        if self.pictures.see(cards) {
            let this = self.clone();
            spawn(async move {
                let news = || (this.news)(News::InView);
                let _ = this.pictures.work_in_view(news).await;
            });
        }
        Ok(self.store.card_pictures(cards)?)
    }

    pub fn feeds(&self) -> Result<Vec<FeedInfo>, ErrorCode> {
        let feeds = self.store.feed_infos()?;
        let mut others = match feeds.iter().any(|feed| feed.stopped.is_some()) {
            true => self.store.replacements()?,
            false => HashMap::new(),
        };
        let feeds = feeds.into_iter().map(|feed| {
            let other = others.remove(&feed.feed.id);
            FeedInfo::with_other(feed, other)
        });
        Ok(feeds.collect())
    }

    /// Subscribes to the feed at a link, or to one that the page there names.
    pub async fn add_feed(self: &Arc<Self>, link: &str) -> Result<FeedInfo, ErrorCode> {
        self.subscribe(&web_link(link)?, None).await
    }

    /// Like `add_feed`, for a link whose own host is on a private network, once the user agreed to
    /// connect to it. `None` when they did not. Wherever else the link leads stays blocked.
    pub async fn allow_private_feed(
        self: &Arc<Self>,
        link: &str,
    ) -> Result<Option<FeedInfo>, ErrorCode> {
        let link = web_link(link)?;
        let place = self.fetcher.private_host(&link).await;
        if let Some((host, port)) = place.clone() {
            let question = Question::AllowAddress { host, port };
            let agreed = self.ask(|_, dialogs| Ok(dialogs.confirm(question)?.then_some(())));
            if agreed.await?.is_none() {
                return Ok(None);
            }
        }
        self.subscribe(&link, place).await.map(Some)
    }

    /// Asks a stopped feed now. `accept` also takes one that seems to be another feed.
    pub async fn retry_feed(
        self: &Arc<Self>,
        id: &str,
        accept: bool,
    ) -> Result<FeedInfo, ErrorCode> {
        let feed = parse_id(id)?;
        let answer = self.refresher.retry(feed, accept).await;
        // Also after a failure: the reason that is shown may be another one now.
        self.brought();
        answer?;
        self.feed(feed)
    }

    async fn subscribe(
        self: &Arc<Self>,
        link: &Url,
        allowed: Option<(String, u16)>,
    ) -> Result<FeedInfo, ErrorCode> {
        let feed = self.refresher.subscribe(link, allowed).await?;
        self.brought();
        self.feed(feed)
    }

    pub async fn find_podcasts(&self, text: &str) -> Result<Vec<api::Podcast>, ErrorCode> {
        podcasts::find(&self.fetcher, &self.pace, text).await
    }

    pub(crate) fn feed(&self, id: Uuid) -> Result<FeedInfo, ErrorCode> {
        let mut feeds = self.store.feed_infos()?.into_iter();
        let feed = feeds.find(|info| info.feed.id == id);
        let feed = feed.ok_or(ErrorCode::NotFound)?;
        let other = match feed.stopped {
            Some(_) => self.store.replacement(id)?,
            None => None,
        };
        Ok(FeedInfo::with_other(feed, other))
    }

    /// Answers with what is stored and marks it read. When that is an excerpt, or lacks
    /// pictures, its page is loaded meanwhile, and the UI hears when that ends. Only an article
    /// with nothing to show waits.
    /// `asked` is whether the user opened it. Otherwise the UI only heard of a change, and a page
    /// that failed is not loaded again, or a site that refuses would be asked again and again.
    pub async fn open_article(
        self: &Arc<Self>,
        id: &str,
        asked: bool,
    ) -> Result<ArticleView, ErrorCode> {
        let mut article = self.article(id)?;
        let id = article.id;
        if asked {
            // Reading matters more than remembering it.
            let _ = self.store.mark_read(id);
        }
        if self.starts_loading(&article, asked) {
            let this = self.clone();
            let loading = spawn(this.load_page(id));
            if article.blocks.is_empty() {
                let _ = loading.await;
                article = self.stored(id)?;
            }
        }
        // The feed may give the full text by now.
        let error = lock(&self.pages).get(&id).copied().flatten();
        let error = error.filter(|_| needs_page(&article));
        let position = match article.audio {
            // Reading matters more than hearing on where it was left.
            Some(_) => self.store.position(id).unwrap_or(0),
            None => 0,
        };
        Ok(ArticleView::new(article, position, error))
    }

    /// Whether to load the page of an article now. If so, the load counts as started.
    fn starts_loading(&self, article: &Article, asked: bool) -> bool {
        if !needs_page(article) || article.entry_link.is_none() {
            return false;
        }
        let mut pages = lock(&self.pages);
        let last = pages.get(&article.id);
        let starts = last.is_none_or(|error| asked && error.is_some());
        if starts {
            pages.insert(article.id, None);
        }
        starts
    }

    /// Loads the page of an article, and tells the UI how that ended.
    async fn load_page(self: Arc<Self>, id: Uuid) {
        let this = self.clone();
        // On its own, so that a panic does not leave it loading for good.
        let loaded = spawn(async move { this.fetch_page(id).await }).await;
        match loaded.unwrap_or(Err(PageError::Error(ErrorCode::Unknown))) {
            Ok(()) => {
                lock(&self.pages).remove(&id);
                self.brought();
            }
            Err(error) => {
                lock(&self.pages).insert(id, Some(error));
                self.wrote();
            }
        }
    }

    async fn fetch_page(&self, id: Uuid) -> Result<(), PageError> {
        let load = || load_full(id, &self.fetcher, &self.pace, &self.store);
        let mut loaded = load().await;
        // The feed may have changed the article meanwhile.
        if loaded.is_ok() && self.stored(id).is_ok_and(|article| needs_page(&article)) {
            loaded = load().await;
        }
        Ok(loaded?)
    }

    /// Changes feeds, folders or many articles, and tells the UI once: its lists may show other
    /// articles now.
    pub fn change<T>(
        self: &Arc<Self>,
        change: impl FnOnce(&Store) -> Result<T, StoreError>,
    ) -> Result<T, ErrorCode> {
        let answer = change(&self.store)?;
        self.wrote();
        Ok(answer)
    }

    /// Like `change`, for what may bring feeds back, which may have no icon yet.
    pub fn give_back(
        self: &Arc<Self>,
        change: impl FnOnce(&Store) -> Result<(), StoreError>,
    ) -> Result<(), ErrorCode> {
        change(&self.store)?;
        self.brought();
        Ok(())
    }

    pub fn restore_feed(self: &Arc<Self>, id: &str) -> Result<(), ErrorCode> {
        let id = parse_id(id)?;
        self.give_back(|store| store.restore_feed(id))
    }

    pub fn change_feed(
        self: &Arc<Self>,
        id: &str,
        change: impl FnOnce(&Store, Uuid) -> Result<(), StoreError>,
    ) -> Result<(), ErrorCode> {
        let id = parse_id(id)?;
        self.change(|store| change(store, id))
    }

    pub fn remove_folder(self: &Arc<Self>, id: &str) -> Result<(), ErrorCode> {
        let id = parse_id(id)?;
        let removed = self.change(|store| store.remove_folder(id))?;
        lock(&self.removed).insert(id, removed);
        Ok(())
    }

    /// Works once for each removal since the start.
    pub fn restore_folder(self: &Arc<Self>, id: &str) -> Result<(), ErrorCode> {
        let id = parse_id(id)?;
        let mut all = lock(&self.removed);
        let removed = all.get(&id).ok_or(ErrorCode::NotFound)?;
        self.give_back(|store| store.restore_folder(removed))?;
        all.remove(&id);
        Ok(())
    }

    /// Deletes old images and small copies, except those of saved articles. It takes a while.
    pub fn clean(&self, now: Timestamp) -> Result<(), ErrorCode> {
        // Each also when the other fails.
        let cleaned = [self.images.clean(now), self.pictures.clean(now)];
        let cleaned = cleaned.into_iter().collect::<Result<(), _>>();
        cleaned.map_err(|_| ErrorCode::Storage)
    }

    /// Opens the link at a position in `ArticleView::links`, but only if it still is `url`: the
    /// article may have changed since the UI got it. `version` is `ArticleView::version`.
    pub fn open_link(
        &self,
        article: &str,
        version: Option<&str>,
        number: usize,
        url: &str,
    ) -> Result<(), ErrorCode> {
        let article = text_of(&self.store, parse_id(article)?, parse_optional_id(version)?)?;
        let links = Addresses::of(&article).links;
        self.open_same(links.get(number).copied(), url)
    }

    /// The same for the discussion of a position in `ArticleView::sources`.
    pub fn open_discussion(
        &self,
        article: &str,
        number: usize,
        url: &str,
    ) -> Result<(), ErrorCode> {
        let sources = self.article(article)?.sources;
        self.open_same(sources.get(number).and_then(discussion), url)
    }

    fn open_same(&self, found: Option<&Url>, url: &str) -> Result<(), ErrorCode> {
        let same = found.filter(|found| found.as_str() == url);
        self.open(same.ok_or(ErrorCode::NotFound)?)
    }

    pub fn open_original(&self, article: &str) -> Result<(), ErrorCode> {
        let article = self.article(article)?;
        self.open(original(&article).ok_or(ErrorCode::NotFound)?)
    }

    pub(crate) fn article(&self, id: &str) -> Result<Article, ErrorCode> {
        self.stored(parse_id(id)?)
    }

    fn stored(&self, id: Uuid) -> Result<Article, ErrorCode> {
        text_of(&self.store, id, None)
    }

    fn open(&self, url: &Url) -> Result<(), ErrorCode> {
        (self.browser)(url).map_err(|_| ErrorCode::Unknown)
    }

    /// The image at a position in `ArticleView::images`, but only if its address still has this hash.
    /// `version` is `ArticleView::version`.
    pub async fn image(
        &self,
        article: Uuid,
        version: Option<Uuid>,
        number: usize,
        hash: u32,
    ) -> Option<Image> {
        let store = self.store.clone();
        // The store blocks.
        let src = spawn_blocking(move || {
            let article = text_of(&store, article, version).ok()?;
            let images = Addresses::of(&article).images;
            let src = images.get(number).copied();
            src.filter(|src| hash_of(src.as_str()) == hash).cloned()
        });
        let src = src.await.ok()??;
        self.images.get(article, &src).await.ok()
    }

    /// An icon or a thumbnail. It asks nobody, and not the store either: a list shows many at once, also while
    /// a refresh writes.
    pub async fn small_copy(&self, file: FileKey) -> Option<Image> {
        let pictures = self.pictures.clone();
        spawn_blocking(move || pictures.read(file)).await.ok()?
    }

    /// Where a file of sound or video is, if its address still has this hash, and the private host that
    /// may be reached for it. It asks the store, which blocks.
    pub fn media(&self, key: &Key) -> Option<(Url, Option<(String, u16)>)> {
        let article = self.store.article(key.article).ok()??;
        let (url, may_use_allowed) = match key.item {
            Item::Episode => (&article.audio.as_ref()?.url, true),
            Item::Block(number) => {
                // A page, or another feed in its comment, must not use what the user allowed for this
                // one.
                let is_from_feed =
                    article.content_source == ContentSource::Feed && article.comment.is_none();
                let url = *Addresses::of(&article).media.get(number)?;
                (url, is_from_feed)
            }
        };
        if hash_of(url.as_str()) != key.hash {
            return None;
        }
        let allowed = match may_use_allowed {
            true => self.store.feed_options(article.feed_id).ok()?.allowed_host,
            false => None,
        };
        Some((url.clone(), allowed))
    }
}

/// The text that `ArticleView::version` names. `None` is the shown one.
fn text_of(store: &Store, article: Uuid, version: Option<Uuid>) -> Result<Article, ErrorCode> {
    match version {
        Some(version) => Ok(store.version(article, version)?),
        None => store.article(article)?.ok_or(ErrorCode::NotFound),
    }
}

/// An ID from the UI. A wrong one names nothing.
pub fn parse_id(id: &str) -> Result<Uuid, ErrorCode> {
    id.parse().map_err(|_| ErrorCode::NotFound)
}

pub fn parse_optional_id(id: Option<&str>) -> Result<Option<Uuid>, ErrorCode> {
    id.map(parse_id).transpose()
}

pub fn parse_list(list: &api::ListId) -> Result<ListId, ErrorCode> {
    Ok(match list {
        api::ListId::Folder { id } => ListId::Folder(parse_id(id)?),
        api::ListId::Feed { id } => ListId::Feed(parse_id(id)?),
    })
}

fn web_link(link: &str) -> Result<Url, ErrorCode> {
    let link = Url::parse(link.trim()).map_err(|_| ErrorCode::InvalidLink)?;
    is_web(&link).then_some(link).ok_or(ErrorCode::InvalidLink)
}

/// Work that can wait for the store, away from what must not. One that panicked is an unknown error.
pub(crate) async fn off_thread<T, E>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<ErrorCode> + Send + 'static,
{
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|_| ErrorCode::Unknown)?
}

/// The day where the user is.
pub fn local_day(now: Timestamp) -> Date {
    TimeZone::system().to_datetime(now).date()
}

/// The clock where the user is, for the limits of the AI.
struct LocalClock;

impl Clock for LocalClock {
    fn moment(&self) -> Moment {
        let now = Timestamp::now();
        Moment {
            now,
            today: local_day(now),
        }
    }

    fn start_of(&self, day: Date) -> Timestamp {
        let start = day.to_datetime(Time::midnight());
        // Where the clock jumps at midnight, the first moment after it. Out of reach is only the end of time.
        let start = TimeZone::system()
            .to_ambiguous_timestamp(start)
            .compatible();
        start.unwrap_or(Timestamp::MAX)
    }
}

/// Opens an address in the user's browser or mail app. The address is passed to the system as it
/// is, and never through a shell.
pub fn open_in_browser(url: &Url) -> io::Result<()> {
    open::that_detached(url.as_str())
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        sync::mpsc::{self, Receiver, Sender},
        thread,
        time::{Duration, Instant},
    };

    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

    use super::*;
    use crate::{dialogs::Nobody, on_event, test_folder::Folder, window::MAIN};

    const LONG: Duration = Duration::from_secs(20);

    /// An app that runs on a thread of its own, and keeps its data in a new folder.
    struct Running {
        app: AppHandle<MockRuntime>,
        go: Sender<()>,
        ended: Receiver<()>,
        /// Not there until the store is opened.
        data: PathBuf,
        _folder: Folder,
    }

    impl Running {
        /// It opens its window only after `open`.
        fn new() -> Running {
            let folder = Folder::new();
            let data = folder.0.join("data");
            let options = Options {
                folder: Some(data.clone()),
                fetcher: Fetcher::new(HashSet::new()),
                browser: Arc::new(|_| Ok(())),
                dialogs: Some(Arc::new(Nobody)),
                secrets: SecretStore::in_memory(),
                updates: UpdateOptions::new(Fetcher::new(HashSet::new())),
                login: None,
                is_hidden: false,
                refresh_wait: Duration::ZERO,
            };
            let (send, started) = mpsc::channel();
            let (go, may_run) = mpsc::channel::<()>();
            let (end, ended) = mpsc::channel();
            thread::spawn(move || {
                // Without the icon of the app: see `context_without_icon` in the tests.
                let mut context = mock_context(noop_assets());
                *context.config_mut() = crate::context::<MockRuntime>().config().clone();
                let app = crate::build_as(mock_builder(), options, context).unwrap();
                send.send(app.handle().clone()).unwrap();
                may_run.recv_timeout(LONG).unwrap();
                app.run(on_event);
                let _ = end.send(());
            });
            let app = started.recv_timeout(LONG).unwrap();
            crate::icon_is_there(&app);
            Running {
                app,
                go,
                ended,
                data,
                _folder: folder,
            }
        }

        fn open(&self) {
            self.go.send(()).unwrap();
            let start = Instant::now();
            while self.app.get_webview_window(MAIN).is_none() {
                assert!(start.elapsed() < LONG, "the window opens");
                thread::sleep(Duration::from_millis(20));
            }
        }

        /// Waits until the main thread did what it had to do.
        fn wait(&self) {
            let (send, done) = mpsc::channel();
            let answer = move || send.send(()).unwrap();
            self.app.run_on_main_thread(answer).unwrap();
            done.recv_timeout(LONG).expect("the main thread is free");
        }
    }

    /// As when an update changes a large database.
    #[test]
    fn the_window_opens_while_the_store_is_busy() {
        let running = Running::new();
        let connection = running.app.state::<Connection>();
        let busy = lock(&connection.backend);
        running.open();
        running.wait();
        assert!(window::is_shown(&running.app));
        assert!(!running.data.exists());
        drop(busy);
        assert!(backend(&running.app).is_ok());
    }

    #[test]
    fn a_window_closed_before_the_settings_are_known_ends_the_app_if_they_say_so() {
        let running = Running::new();
        std::fs::create_dir(&running.data).unwrap();
        let store = Store::open(&running.data.join("feedstone.db")).unwrap();
        let mut settings = store.settings().unwrap();
        settings.keep_running = false;
        store.save_settings(&settings).unwrap();
        drop(store);

        let connection = running.app.state::<Connection>();
        let busy = lock(&connection.backend);
        running.open();
        let window = running.app.get_webview_window(MAIN).unwrap();
        window.close().unwrap();
        running.wait();
        assert!(!window::is_shown(&running.app));
        assert!(running.ended.try_recv().is_err(), "it is not known yet");
        drop(busy);
        running.ended.recv_timeout(LONG).expect("the app ends");
    }
}
