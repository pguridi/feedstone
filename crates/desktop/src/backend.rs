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
    fetch::{Fetcher, is_web},
    images::{Image, Images},
    media::{Item, Key, Media},
    pipeline::{Pace, Refresher, load_full, needs_page},
    sources::Sources,
    store::{Article, ContentSource, ListId, RemovedFolder, Store, StoreError},
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use tauri::{
    AppHandle, Manager, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use url::Url;
use uuid::Uuid;

use crate::{
    api::{self, ArticleView, ErrorCode, FeedInfo, PageError},
    catch_up::CatchUp,
    changes,
    dialogs::{Dialogs, Native, Patient, Question},
    images::hash_of,
    podcasts,
    refresh::Clicks,
    updates::UpdateOptions,
    view::{Addresses, discussion, original},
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
    pub updates: UpdateOptions,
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
        refresh_wait: Duration,
    ) -> Self {
        let fetcher = Arc::new(fetcher);
        Connection {
            folder,
            media: Arc::new(Media::new(fetcher.clone())),
            fetcher,
            browser,
            dialogs,
            refresh_wait,
            backend: Mutex::new(None),
        }
    }

    fn open<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Arc<Backend>, ErrorCode> {
        let mut backend = lock(&self.backend);
        if let Some(backend) = &*backend {
            return Ok(backend.clone());
        }
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => app.path().app_data_dir().map_err(|_| ErrorCode::Storage)?,
        };
        create_private(&folder).map_err(|_| ErrorCode::Storage)?;
        let store = Arc::new(Store::open(&folder.join("feedstone.db"))?);
        let dialogs = self.dialogs.clone();
        let dialogs = dialogs.unwrap_or_else(|| Arc::new(Native(app.clone())));
        let app = app.clone();
        let opened = Arc::new(Backend::new(
            store,
            folder.join("images"),
            self.fetcher.clone(),
            self.browser.clone(),
            dialogs,
            Box::new(move || changes::tell(&app)),
            self.refresh_wait,
        ));
        *backend = Some(opened.clone());
        Ok(opened)
    }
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
    browser: Browser,
    pub(crate) dialogs: Patient,
    /// Held while a dialog is open.
    pub(crate) asking: tokio::sync::Mutex<()>,
    pub(crate) catch_up: Mutex<CatchUp>,
    /// The folders that were removed since the start, for Undo.
    removed: Mutex<HashMap<Uuid, RemovedFolder>>,
    changed: Box<dyn Fn() + Send + Sync>,
    pub(crate) clicks: Mutex<Clicks>,
    /// Why the page of an article could not be loaded, or `None` while it loads. Without the pages
    /// that arrived.
    pages: Mutex<HashMap<Uuid, Option<PageError>>>,
}

impl Backend {
    pub fn new(
        store: Arc<Store>,
        images: PathBuf,
        fetcher: Arc<Fetcher>,
        browser: Browser,
        dialogs: Arc<dyn Dialogs>,
        changed: Box<dyn Fn() + Send + Sync>,
        refresh_wait: Duration,
    ) -> Self {
        let pace = Arc::new(Pace::new());
        let sources = Arc::new(Sources::built_in());
        Backend {
            refresher: Refresher::new(store.clone(), fetcher.clone(), sources, pace.clone()),
            images: Images::new(images, store.clone(), fetcher.clone()),
            store,
            fetcher,
            pace,
            browser,
            dialogs: Patient::new(dialogs),
            asking: Default::default(),
            catch_up: Mutex::default(),
            removed: Mutex::default(),
            changed,
            clicks: Mutex::new(Clicks::new(refresh_wait)),
            pages: Mutex::default(),
        }
    }

    /// Tells the UI that articles or feeds changed.
    pub fn changed(&self) {
        (self.changed)();
    }

    /// To be called after what `Store::catch_up` names.
    fn wrote(self: &Arc<Self>) {
        self.changed();
        self.catch_up();
    }

    pub fn feeds(&self) -> Result<Vec<FeedInfo>, ErrorCode> {
        let feeds = self.store.feed_infos()?;
        Ok(feeds.into_iter().map(FeedInfo::from).collect())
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

    async fn subscribe(
        self: &Arc<Self>,
        link: &Url,
        allowed: Option<(String, u16)>,
    ) -> Result<FeedInfo, ErrorCode> {
        let feed = self.refresher.subscribe(link, allowed).await?;
        self.wrote();
        self.feed(feed)
    }

    pub async fn find_podcasts(&self, text: &str) -> Result<Vec<api::Podcast>, ErrorCode> {
        podcasts::find(&self.fetcher, &self.pace, text).await
    }

    fn feed(&self, id: Uuid) -> Result<FeedInfo, ErrorCode> {
        let mut feeds = self.store.feed_infos()?.into_iter();
        let feed = feeds.find(|info| info.feed.id == id);
        feed.map(FeedInfo::from).ok_or(ErrorCode::NotFound)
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
            Ok(()) => lock(&self.pages).remove(&id),
            Err(error) => lock(&self.pages).insert(id, Some(error)),
        };
        self.wrote();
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
        self.change(|store| store.restore_folder(removed))?;
        all.remove(&id);
        Ok(())
    }

    /// Deletes old images, except those of saved articles. It takes a while.
    pub fn clean(&self, now: Timestamp) -> Result<(), ErrorCode> {
        self.images.clean(now).map_err(|_| ErrorCode::Storage)
    }

    /// Opens the link at a position in `ArticleView::links`, but only if it still is `url`: the
    /// article may have changed since the UI got it.
    pub fn open_link(&self, article: &str, number: usize, url: &str) -> Result<(), ErrorCode> {
        let article = self.article(article)?;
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

    fn article(&self, id: &str) -> Result<Article, ErrorCode> {
        self.stored(parse_id(id)?)
    }

    fn stored(&self, id: Uuid) -> Result<Article, ErrorCode> {
        self.store.article(id)?.ok_or(ErrorCode::NotFound)
    }

    fn open(&self, url: &Url) -> Result<(), ErrorCode> {
        (self.browser)(url).map_err(|_| ErrorCode::Unknown)
    }

    /// The image at a position in `ArticleView::images`, but only if its address still has this hash.
    pub async fn image(&self, article: Uuid, number: usize, hash: u32) -> Option<Image> {
        let store = self.store.clone();
        // The store blocks.
        let src = spawn_blocking(move || {
            let article = store.article(article).ok()??;
            let images = Addresses::of(&article).images;
            let src = images.get(number).copied();
            src.filter(|src| hash_of(src.as_str()) == hash).cloned()
        });
        let src = src.await.ok()??;
        self.images.get(article, &src).await.ok()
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

/// The day where the user is.
pub fn local_day(now: Timestamp) -> Date {
    TimeZone::system().to_datetime(now).date()
}

/// Opens an address in the user's browser or mail app. The address is passed to the system as it
/// is, and never through a shell.
pub fn open_in_browser(url: &Url) -> io::Result<()> {
    open::that_detached(url.as_str())
}
