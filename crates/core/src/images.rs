//! The images of articles: fetched once, checked, and kept in files.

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
    pub bytes: Arc<[u8]>,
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
        };
        let response = self.fetcher.get_bytes(request).await?;
        if response.status != 200 {
            return Err(FetchError::Status(response.status).into());
        }
        let image = accept(response.body)?;
        let (store, path) = (self.store.clone(), self.path(key));
        let bytes = image.bytes.clone();
        blocking(move || {
            write(&path, &bytes)?;
            Ok(store.save_image(key, Timestamp::now())?)
        })
        .await?;
        Ok(image)
    }

    /// Deletes the images fetched more than 30 days before `now`, except those that the articles
    /// in `keep` use. Meant for once a day. It blocks.
    pub fn clean(&self, keep: &[Uuid], now: Timestamp) -> Result<(), ImageError> {
        let known: HashSet<String> = self
            .store
            .expire_images(now - KEPT_FOR, keep)?
            .into_iter()
            .map(file_name)
            .collect();
        let files = match fs::read_dir(&self.folder) {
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

fn file_name(key: ImageKey) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_ours(name: &str) -> bool {
    name.ends_with(".tmp") || (name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Writes a file so that its final name never holds half an image.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let half = path.with_file_name(format!("{}.tmp", Uuid::now_v7()));
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(&half, bytes)?;
    fs::rename(half, path)
}

fn accept(bytes: Vec<u8>) -> Result<Image, ImageError> {
    let (mime, width, height) = inspect(&bytes).ok_or(ImageError::NotAccepted)?;
    // Two numbers of 32 bits always fit.
    let pixels = u64::from(width) * u64::from(height);
    if (2..=MAX_PIXELS).contains(&pixels) {
        let bytes = bytes.into();
        Ok(Image { mime, bytes })
    } else {
        Err(ImageError::NotAccepted)
    }
}

/// The type of an image and the width and height it declares, or `None` for anything else.
fn inspect(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (width, height) = (array(bytes, 16)?, array(bytes, 20)?);
        (array(bytes, 12)? == *b"IHDR").then_some(())?;
        return Some((
            "image/png",
            u32::from_be_bytes(width),
            u32::from_be_bytes(height),
        ));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let (width, height) = (array(bytes, 6)?, array(bytes, 8)?);
        return Some(("image/gif", le(width), le(height)));
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        let (width, height) = jpeg_size(bytes)?;
        return Some(("image/jpeg", width, height));
    }
    if bytes.starts_with(b"RIFF") && array(bytes, 8)? == *b"WEBP" {
        let (width, height) = webp_size(bytes)?;
        return Some(("image/webp", width, height));
    }
    if array(bytes, 4)? == *b"ftyp" && is_avif(bytes) {
        let (width, height) = avif_size(bytes)?;
        return Some(("image/avif", width, height));
    }
    None
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk().copied()
}

fn le(bytes: [u8; 2]) -> u32 {
    u16::from_le_bytes(bytes).into()
}

/// Reads the segments up to the one with the size.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        let [0xff, marker] = array(bytes, at)? else {
            return None;
        };
        match marker {
            // Padding.
            0xff => at += 1,
            // Every kind of frame. The three left out share the range but hold tables.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let (height, width) = (array(bytes, at + 5)?, array(bytes, at + 7)?);
                let read = |value| u32::from(u16::from_be_bytes(value));
                return Some((read(width), read(height)));
            }
            // Pixels, the end, or a second start, before any size.
            0xd8..=0xda => return None,
            _ => {
                let length = usize::from(u16::from_be_bytes(array(bytes, at + 2)?));
                if length < 2 {
                    return None;
                }
                at += 2 + length;
            }
        }
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match &array(bytes, 12)? {
        // The two highest bits of each ask for scaling.
        b"VP8 " => {
            let (width, height) = (array(bytes, 26)?, array(bytes, 28)?);
            Some((le(width) & 0x3fff, le(height) & 0x3fff))
        }
        b"VP8L" => {
            let size = u32::from_le_bytes(array(bytes, 21)?);
            Some(((size & 0x3fff) + 1, (size >> 14 & 0x3fff) + 1))
        }
        b"VP8X" => {
            let [a, b, c, d, e, f] = array(bytes, 24)?;
            let read = |bytes| u32::from_le_bytes(bytes) + 1;
            Some((read([a, b, c, 0]), read([d, e, f, 0])))
        }
        _ => None,
    }
}

/// Whether the file says it is AVIF, in its main brand or in the list after it.
fn is_avif(bytes: &[u8]) -> bool {
    let size = array(bytes, 0).map_or(0, u32::from_be_bytes) as usize;
    let brands = bytes.get(8..size).unwrap_or_default();
    let (brands, _) = brands.as_chunks::<4>();
    // The second one is a version.
    let mut brands = brands.iter().enumerate().filter(|(n, _)| *n != 1);
    brands.any(|(_, brand)| brand == b"avif")
}

/// The largest size in an AVIF file. It may hold several, for example of a thumbnail. They are
/// searched for in all bytes and not by following the boxes, because a crafted file could hide one
/// from a reader that understands the boxes differently than the browser.
fn avif_size(bytes: &[u8]) -> Option<(u32, u32)> {
    bytes
        .windows(16)
        .filter(|window| window.starts_with(b"ispe"))
        .filter_map(|size| {
            let (width, height) = (array(size, 8)?, array(size, 12)?);
            Some((u32::from_be_bytes(width), u32::from_be_bytes(height)))
        })
        .max_by_key(|(width, height)| u64::from(*width) * u64::from(*height))
}
