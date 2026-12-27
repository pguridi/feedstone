//! What the commands and the image scheme work with, once the store is open.

use std::{io, sync::Arc};

use feedstone_core::{
    images::{Image, Images},
    store::{Article, Store},
};
use url::Url;
use uuid::Uuid;

use crate::{
    api::ErrorCode,
    view::{Addresses, original},
};

type Browser = Box<dyn Fn(&Url) -> io::Result<()> + Send + Sync>;

/// Give it to the app with `Builder::manage`. Without it, no article exists.
pub struct Backend {
    store: Arc<Store>,
    images: Images,
    browser: Browser,
}

impl Backend {
    /// `browser` opens an address outside the app. Normally that is [`open_in_browser`].
    pub fn new(
        store: Arc<Store>,
        images: Images,
        browser: impl Fn(&Url) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        Backend {
            store,
            images,
            browser: Box::new(browser),
        }
    }

    /// Opens the link at a position in `ArticleView::links`, but only if it still is `url`: the
    /// article may have changed since the UI got it.
    pub(crate) fn open_link(
        &self,
        article: &str,
        number: usize,
        url: &str,
    ) -> Result<(), ErrorCode> {
        let article = self.article(article)?;
        match Addresses::of(&article.blocks).links.get(number) {
            Some(link) if link.as_str() == url => self.open(link),
            _ => Err(ErrorCode::NotFound),
        }
    }

    pub(crate) fn open_original(&self, article: &str) -> Result<(), ErrorCode> {
        let article = self.article(article)?;
        self.open(original(&article).ok_or(ErrorCode::NotFound)?)
    }

    fn article(&self, id: &str) -> Result<Article, ErrorCode> {
        let id = id.parse().map_err(|_| ErrorCode::NotFound)?;
        self.store.article(id)?.ok_or(ErrorCode::NotFound)
    }

    fn open(&self, url: &Url) -> Result<(), ErrorCode> {
        (self.browser)(url).map_err(|_| ErrorCode::Unknown)
    }

    /// The image at a position in `ArticleView::images`.
    pub(crate) async fn image(&self, article: Uuid, number: usize) -> Option<Image> {
        let store = self.store.clone();
        // The store blocks.
        let src = tauri::async_runtime::spawn_blocking(move || {
            let article = store.article(article).ok()??;
            let images = Addresses::of(&article.blocks).images;
            images.get(number).map(|src| (*src).clone())
        });
        let src = src.await.ok()??;
        self.images.get(article, &src).await.ok()
    }
}

/// Opens an address in the user's browser or mail app. The address is passed to the system as it
/// is, and never through a shell.
pub fn open_in_browser(url: &Url) -> io::Result<()> {
    open::that_detached(url.as_str())
}
