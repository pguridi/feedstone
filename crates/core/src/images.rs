//! The images of articles: fetched once, checked, and kept in files.

pub(crate) mod format;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use tokio::sync::{OnceCell, Semaphore};
use url::Url;
use uuid::Uuid;

use crate::fetch::{FetchError, Fetcher, Request};
use crate::pictures::file_name;
use crate::store::{Store, StoreError};

const MAX_BYTES: usize = 10_000_000;
/// A browser needs four bytes for each pixel, however small the file is.
const MAX_PIXELS: u64 = 50_000_000;
const MAX_FETCHES: usize = 6;
const KEPT_FOR: SignedDuration = SignedDuration::from_hours(30 * 24);
/// A file that the database does not know may belong to a fetch that is about to finish.
const LOST_AFTER: SignedDuration = SignedDuration::from_hours(24);

/// The SHA-256 of an address. Files are named after it, so an address never becomes a path.
pub(crate) type ImageKey = [u8; 32];

#[derive(Clone, Debug)]
pub struct Image {
    /// From the bytes, not from what the server said.
    pub mime: &'static str,
    pub bytes: Arc<Vec<u8>>,
}

/// Why there is no image. The messages never contain the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("the image could not be fetched")]
    Fetch(#[from] FetchError),
    /// Not one of the accepted kinds, too many pixels, or a tracking pixel.
    #[error("not an image that is shown")]
    NotAccepted,
    #[error("there is no such article")]
    UnknownArticle,
    #[error("the image could not be stored")]
    Storage,
}

impl From<StoreError> for ImageError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => ImageError::UnknownArticle,
            _ => ImageError::Storage,
        }
    }
}

impl From<io::Error> for ImageError {
    fn from(_: io::Error) -> Self {
        ImageError::Storage
    }
}

type Loading = Arc<OnceCell<Result<Image, ImageError>>>;

/// The image cache.
pub struct Images {
    folder: PathBuf,
    store: Arc<Store>,
    fetcher: Arc<Fetcher>,
    fetches: Semaphore,
    /// The images being fetched now, so that others wait for the same fetch.
    loading: Mutex<HashMap<ImageKey, Loading>>,
}

impl Images {
    /// `folder` is made when the first image arrives. Nothing else may keep files there.
    pub fn new(folder: PathBuf, store: Arc<Store>, fetcher: Arc<Fetcher>) -> Images {
        Images {
            folder,
            store,
            fetcher,
            fetches: Semaphore::new(MAX_FETCHES),
            loading: Mutex::default(),
        }
    }

    /// The image at `src`, which must come from the blocks of `article`. Needs a Tokio runtime.
    pub async fn get(&self, article: Uuid, src: &Url) -> Result<Image, ImageError> {
        let key: ImageKey = Sha256::digest(src.as_str()).into();
        if let Some(image) = self.stored(article, key).await? {
            return Ok(image);
        }
        let loading = self.loading().entry(key).or_default().clone();
        let image = loading.get_or_init(|| self.fetch(key, src)).await.clone();
        {
            let mut all = self.loading();
            if all.get(&key).is_some_and(|now| Arc::ptr_eq(now, &loading)) {
                all.remove(&key);
            }
        }
        // Here and not in `fetch`, because each article that waited uses the image.
        let store = self.store.clone();
        let image = image?;
        blocking(move || Ok(store.use_image(article, key)?)).await?;
        Ok(image)
    }

    /// Reads an image from disk, and remembers that the article uses it.
    async fn stored(&self, article: Uuid, key: ImageKey) -> Result<Option<Image>, ImageError> {
        let (store, path) = (self.store.clone(), self.path(key));
        blocking(move || {
            if !store.use_image(article, key)? {
                return Ok(None);
            }
            // A missing or damaged file is fetched again.
            Ok(fs::read(path).ok().and_then(|bytes| accept(bytes).ok()))
        })
        .await
    }

    async fn fetch(&self, key: ImageKey, src: &Url) -> Result<Image, ImageError> {
        let _permit = self.fetches.acquire().await.expect("it is never closed");
        let request = Request {
            url: src.clone(),
            max_bytes: MAX_BYTES,
            etag: None,
            last_modified: None,
            read: None,
        };
        let response = self.fetcher.get_bytes(request).await?;
        if response.status != 200 {
            return Err(FetchError::Status(response.status).into());
        }
        let (store, path) = (self.store.clone(), self.path(key));
        blocking(move || {
            let image = accept(response.body)?;
            write(&path, &image.bytes)?;
            store.save_image(key, Timestamp::now())?;
            Ok(image)
        })
        .await
    }

    /// Deletes the images fetched more than 30 days before `now`, except those of saved
    /// articles. Meant for once a day. It blocks.
    pub fn clean(&self, now: Timestamp) -> Result<(), ImageError> {
        let known = self.store.expire_images(now - KEPT_FOR)?;
        Ok(remove_unknown(&self.folder, known, now)?)
    }

    fn path(&self, key: ImageKey) -> PathBuf {
        self.folder.join(file_name(key))
    }

    fn loading(&self) -> std::sync::MutexGuard<'_, HashMap<ImageKey, Loading>> {
        self.loading.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs work with files or the database away from the threads that serve the network.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ImageError> + Send + 'static,
) -> Result<T, ImageError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err(ImageError::Storage))
}

/// Deletes our files in a folder that are not among these, unless somebody may be about to need them.
pub(crate) fn remove_unknown(
    folder: &Path,
    known: impl IntoIterator<Item = [u8; 32]>,
    now: Timestamp,
) -> io::Result<()> {
    let known: HashSet<String> = known.into_iter().map(file_name).collect();
    let files = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        files => files?,
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some(name) = name.to_str().filter(|name| is_ours(name)) else {
            continue;
        };
        if known.contains(name) {
            continue;
        }
        // Someone else may have deleted it since.
        let Ok(changed) = file.metadata().and_then(|data| data.modified()) else {
            continue;
        };
        if Timestamp::try_from(changed).is_ok_and(|at| at < now - LOST_AFTER) {
            fs::remove_file(file.path())?;
        }
    }
    Ok(())
}

fn is_ours(name: &str) -> bool {
    name.ends_with(".tmp") || (name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Writes a file so that its final name never holds half an image.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let half = path.with_file_name(format!("{}.tmp", Uuid::now_v7()));
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(&half, bytes)?;
    fs::rename(half, path)
}

fn accept(bytes: Vec<u8>) -> Result<Image, ImageError> {
    let (mime, (width, height)) = format::inspect(&bytes).ok_or(ImageError::NotAccepted)?;
    // Two numbers of 32 bits always fit.
    let pixels = u64::from(width) * u64::from(height);
    if mime != format::ICO && (2..=MAX_PIXELS).contains(&pixels) {
        let bytes = Arc::new(bytes);
        Ok(Image { mime, bytes })
    } else {
        Err(ImageError::NotAccepted)
    }
}
