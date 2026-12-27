//! What the commands and the image scheme work with, once the store is open.

use std::{
    collections::HashMap,
    fs::DirBuilder,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use feedstone_core::{
    fetch::{Fetcher, is_web},
    images::{Image, Images},
    pipeline::{load_full, subscribe},
    store::{Article, ContentSource, Store, StoreError},
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use tauri::{
    AppHandle, Manager, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use url::Url;
use uuid::Uuid;

use crate::{
    api::{ArticleView, ErrorCode, FeedInfo, PageError},
    changes,
    refresh::Refreshes,
    view::{Addresses, original},
};

/// Opens an address outside the app.
pub type Browser = Arc<dyn Fn(&Url) -> io::Result<()> + Send + Sync>;

/// A page is not loaded again before this. The UI opens an article again when it hears that its page
/// failed, and that must not go in circles.
const RETRY: Duration = Duration::from_secs(60);

/// What the app is built with.
pub struct Options {
    /// Where the app keeps its data. `None` is the folder that the system gives to the app.
    pub folder: Option<PathBuf>,
    pub fetcher: Fetcher,
    /// Normally [`open_in_browser`].
    pub browser: Browser,
}

/// Opens the store when it is first needed. After a failure the next command tries again, and the
/// file stays as it is.
pub struct Connection {
    folder: Option<PathBuf>,
    fetcher: Arc<Fetcher>,
    browser: Browser,
    backend: Mutex<Option<Arc<Backend>>>,
}

impl Connection {
    pub fn new(options: Options) -> Self {
        Connection {
            folder: options.folder,
            fetcher: Arc::new(options.fetcher),
            browser: options.browser,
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
        let app = app.clone();
        let opened = Arc::new(Backend::new(
            store,
            folder.join("images"),
            self.fetcher.clone(),
            self.browser.clone(),
            Box::new(move || changes::tell(&app)),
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
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The last try to load the page of an article.
struct PageLoad {
    at: Instant,
    /// `None` while it runs.
    error: Option<PageError>,
}

pub struct Backend {
    pub(crate) store: Arc<Store>,
    pub(crate) fetcher: Arc<Fetcher>,
    pub(crate) refreshes: Refreshes,
    images: Images,
    browser: Browser,
    changed: Box<dyn Fn() + Send + Sync>,
    /// Without the pages that arrived.
    pages: Mutex<HashMap<Uuid, PageLoad>>,
}

impl Backend {
    pub fn new(
        store: Arc<Store>,
        images: PathBuf,
        fetcher: Arc<Fetcher>,
        browser: Browser,
        changed: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        Backend {
            images: Images::new(images, store.clone(), fetcher.clone()),
            store,
            fetcher,
            refreshes: Refreshes::default(),
            browser,
            changed,
            pages: Mutex::default(),
        }
    }

    /// Tells the UI that articles or feeds changed.
    pub fn changed(&self) {
        (self.changed)();
    }

    pub fn feeds(&self) -> Result<Vec<FeedInfo>, ErrorCode> {
        let feeds = self.store.feed_infos()?;
        Ok(feeds.into_iter().map(FeedInfo::from).collect())
    }

    /// Subscribes to the feed at a link, or to one that the page there names.
    pub async fn add_feed(&self, link: &str) -> Result<FeedInfo, ErrorCode> {
        let link = Url::parse(link.trim()).map_err(|_| ErrorCode::InvalidLink)?;
        if !is_web(&link) {
            return Err(ErrorCode::InvalidLink);
        }
        let feed = subscribe(&link, &self.fetcher, &self.store).await?;
        self.changed();
        let mut feeds = self.store.feed_infos()?.into_iter();
        let added = feeds.find(|info| info.feed.id == feed);
        added.map(FeedInfo::from).ok_or(ErrorCode::NotFound)
    }

    /// Answers with what is stored and marks it read. When that is an excerpt, its page is loaded
    /// meanwhile, and the UI hears when that ends. Only an article with nothing to show waits.
    pub async fn open_article(self: &Arc<Self>, id: &str) -> Result<ArticleView, ErrorCode> {
        let mut article = self.article(id)?;
        let id = article.id;
        // Reading matters more than remembering it.
        let _ = self.store.mark_read(id);
        if self.starts_loading(&article) {
            let this = self.clone();
            let loading = spawn(async move { this.load_page(id).await });
            if article.blocks.is_empty() {
                let _ = loading.await;
                article = self.stored(id)?;
            }
        }
        let error = lock(&self.pages).get(&id).and_then(|page| page.error);
        Ok(ArticleView::new(article, error))
    }

    /// Whether to load the page of an article now. If so, the load counts as started.
    fn starts_loading(&self, article: &Article) -> bool {
        if !needs_page(article) || article.link.is_none() {
            return false;
        }
        let mut pages = lock(&self.pages);
        pages.retain(|_, page| page.at.elapsed() < RETRY);
        if pages.contains_key(&article.id) {
            return false;
        }
        let at = Instant::now();
        pages.insert(article.id, PageLoad { at, error: None });
        true
    }

    async fn load_page(&self, id: Uuid) {
        let load = || load_full(id, &self.fetcher, &self.store);
        let mut loaded = load().await;
        // The feed may have changed the article meanwhile.
        if loaded.is_ok() && self.stored(id).is_ok_and(|article| needs_page(&article)) {
            loaded = load().await;
        }
        let mut pages = lock(&self.pages);
        match loaded {
            Ok(()) => pages.remove(&id),
            Err(error) => {
                let error = Some(error.into());
                let at = Instant::now();
                pages.insert(id, PageLoad { at, error })
            }
        };
        drop(pages);
        self.changed();
    }

    /// Changes a feed and tells the UI, because Home may show other articles now.
    pub fn change_feed(
        &self,
        id: &str,
        change: impl FnOnce(&Store, Uuid) -> Result<(), StoreError>,
    ) -> Result<(), ErrorCode> {
        change(&self.store, parse_id(id)?)?;
        self.changed();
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
        match Addresses::of(&article.blocks).links.get(number) {
            Some(link) if link.as_str() == url => self.open(link),
            _ => Err(ErrorCode::NotFound),
        }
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

    /// The image at a position in `ArticleView::images`.
    pub async fn image(&self, article: Uuid, number: usize) -> Option<Image> {
        let store = self.store.clone();
        // The store blocks.
        let src = spawn_blocking(move || {
            let article = store.article(article).ok()??;
            let images = Addresses::of(&article.blocks).images;
            images.get(number).map(|src| (*src).clone())
        });
        let src = src.await.ok()??;
        self.images.get(article, &src).await.ok()
    }
}

/// An ID from the UI. A wrong one names nothing.
pub fn parse_id(id: &str) -> Result<Uuid, ErrorCode> {
    id.parse().map_err(|_| ErrorCode::NotFound)
}

/// Whether the feed gave only an excerpt, and the page for it is missing or outdated. The text of a
/// feed is cleaner than that of a page, so a full one is enough.
fn needs_page(article: &Article) -> bool {
    let has_page = article.content_source == ContentSource::Page && !article.page_outdated;
    article.feed_is_excerpt && !has_page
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
