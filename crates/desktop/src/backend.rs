//! What the commands and the image scheme work with, once the store is open.

use std::sync::Arc;

use feedstone_core::{
    images::{Image, Images},
    store::Store,
};
use uuid::Uuid;

use crate::view::Addresses;

/// Give it to the app with `Builder::manage`. Without it, no article exists.
pub struct Backend {
    store: Arc<Store>,
    images: Images,
}

impl Backend {
    pub fn new(store: Arc<Store>, images: Images) -> Self {
        Backend { store, images }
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
