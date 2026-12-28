//! Audio and video files, read in parts while they play. Nothing is written to the disk.
//!
//! The server is hostile: it may send another file for each part, too much, too little, or never end.
//! Playlists are refused, because the player of the system would fetch what they name by itself.

mod format;

use std::collections::HashSet;
use std::collections::hash_map::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{OnceCell, Semaphore, watch};
use url::Url;
use uuid::Uuid;

use crate::fetch::{FetchError, Fetcher, PartFault, PartRequest, PartResponse};

/// How much is asked from a server at a time.
const CHUNK: usize = 512 * 1024;
/// How many chunks of a file are kept.
const KEPT: usize = 32;
/// The longest answer, and that to a request without an end.
const MAX_ANSWER: u64 = 8 << 20;
const OPEN_ANSWER: u64 = 1 << 20;
const MAX_FILE: u64 = 4 << 30;
/// How many requests run at a time, also while a file takes the place of another.
const MAX_REQUESTS: usize = 2;
/// How much may be loaded for a file while it is open: this many times its size, and so much more.
const MAX_LOADS: u64 = 3;
const MORE_TRAFFIC: u64 = 64 << 20;

/// Names a file for the player, without its address, which may hold a secret.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub article: Uuid,
    pub item: Item,
    /// Of the address, because an article may change.
    pub hash: u32,
}

/// Which file of an article.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    Episode,
    Block(usize),
}

/// Some bytes of a file, from `start` on.
#[derive(Debug)]
pub struct Part {
    /// From the bytes, not from what the server said.
    pub mime: &'static str,
    pub start: u64,
    /// How long the whole file is.
    pub total: u64,
    pub bytes: Vec<u8>,
}

/// Why there are no bytes. The messages never contain the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    #[error("the file is not open")]
    NotOpen,
    #[error("the server does not send parts of the file")]
    NoRanges,
    #[error("not a kind of audio or video that is played")]
    NotMedia,
    /// The file, the range, or all that was loaded of the file.
    #[error("too large")]
    TooLarge,
    #[error("the file has no such bytes")]
    OutOfRange,
    /// The next read is of the new file.
    #[error("the file is another one now")]
    Changed,
    #[error("the file could not be fetched")]
    Fetch(FetchError),
}

/// Reads one file at a time. An app has one.
pub struct Media {
    fetcher: Arc<Fetcher>,
    limits: Limits,
    opened: Mutex<Opened>,
}

/// Shared by all files, because one that was replaced may still be asked for a moment.
#[derive(Clone)]
struct Limits {
    requests: Arc<Semaphore>,
    /// Held while a chunk is read ahead.
    ahead: Arc<Semaphore>,
}

#[derive(Default)]
struct Opened {
    file: Option<Arc<File>>,
    /// The last one that was read without being open.
    missing: Option<Key>,
}

impl Opened {
    fn file(&self, key: &Key) -> Option<&Arc<File>> {
        self.file.as_ref().filter(|file| file.key == *key)
    }
}

impl Media {
    pub fn new(fetcher: Arc<Fetcher>) -> Media {
        Media {
            fetcher,
            limits: Limits {
                requests: Arc::new(Semaphore::new(MAX_REQUESTS)),
                ahead: Arc::new(Semaphore::new(1)),
            },
            opened: Mutex::default(),
        }
    }

    /// Replaces what was open, whose reads end with `NotOpen`. The same file with the same address
    /// stays as it is, because two reads can find at once that it is not open. `allowed` is the private
    /// host that the user allowed for the feed.
    pub fn open(&self, key: Key, url: Url, allowed: Option<(String, u16)>) {
        let mut opened = lock(&self.opened);
        let is_same =
            |file: &Arc<File>| file.key == key && file.first == url && file.allowed == allowed;
        if opened.file.as_ref().is_some_and(is_same) {
            return;
        }
        let fetcher = match &allowed {
            // For this file alone. Any other that leads to the same host is still refused.
            Some(place) => Arc::new(Fetcher::new(HashSet::from([place.clone()]))),
            None => self.fetcher.clone(),
        };
        let file = Arc::new(File {
            key,
            first: url,
            allowed,
            fetcher,
            limits: self.limits.clone(),
            is_closed: watch::Sender::new(false),
            state: Mutex::default(),
        });
        opened.missing = None;
        if let Some(old) = opened.file.replace(file) {
            old.is_closed.send_replace(true);
        }
    }

    /// Reads from `start` to `end`, which is included, as in HTTP. `None` is the end of the file, but
    /// the answer is then cut to 1 MB: an index of a file must arrive whole, and is asked with its end.
    /// Needs a Tokio runtime.
    pub async fn read(&self, key: &Key, start: u64, end: Option<u64>) -> Result<Part, MediaError> {
        let file = {
            let mut opened = lock(&self.opened);
            match opened.file(key) {
                Some(file) => file.clone(),
                None => {
                    opened.missing = Some(key.clone());
                    return Err(MediaError::NotOpen);
                }
            }
        };
        let read = file.unless_closed(file.read(start, end)).await;
        let read = read.unwrap_or(Err(MediaError::NotOpen));
        lock(&file.state).problem = read.as_ref().err().copied();
        read
    }

    /// Why the last read of it failed. None after one that worked.
    pub fn problem(&self, key: &Key) -> Option<MediaError> {
        let opened = lock(&self.opened);
        match opened.file(key) {
            Some(file) => lock(&file.state).problem,
            None => (opened.missing.as_ref() == Some(key)).then_some(MediaError::NotOpen),
        }
    }
}

/// The file that is open.
struct File {
    key: Key,
    /// From the feed. It may lead to another one.
    first: Url,
    allowed: Option<(String, u16)>,
    fetcher: Arc<Fetcher>,
    limits: Limits,
    is_closed: watch::Sender<bool>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    content: Content,
    /// Counts how often the server had another file. A read belongs to one of them.
    version: u64,
    /// The file changed, and no read has told so yet.
    is_change_untold: bool,
    /// How many bytes arrived since the file was opened, and how long the file is or was at last.
    traffic: u64,
    size: u64,
    problem: Option<MediaError>,
}

/// What is known of one version of the file.
#[derive(Default)]
struct Content {
    /// Since the first chunk arrived.
    known: Option<Known>,
    /// Where the first address led, if that is elsewhere.
    last: Option<Url>,
    /// The least used one first.
    kept: Vec<(u64, Chunk)>,
    /// The chunks that are loaded now, so that others wait for the same request.
    loading: HashMap<u64, Loading>,
    /// The last chunk that was read ahead. It is not tried again and again when that fails.
    ahead: Option<u64>,
}

#[derive(Clone)]
struct Known {
    mime: &'static str,
    total: u64,
    etag: Option<String>,
}

type Chunk = Arc<Vec<u8>>;
type Loading = Arc<OnceCell<Result<Chunk, MediaError>>>;

impl Content {
    fn chunk(&mut self, number: u64) -> Option<Chunk> {
        let place = self.kept.iter().position(|(kept, _)| *kept == number)?;
        let found = self.kept.remove(place);
        let chunk = found.1.clone();
        self.kept.push(found);
        Some(chunk)
    }

    fn keep(&mut self, number: u64, chunk: Chunk) {
        if self.kept.len() == KEPT {
            self.kept.remove(0);
        }
        self.kept.push((number, chunk));
    }
}

impl State {
    /// Forgets the file that the server had.
    fn change(&mut self) -> MediaError {
        self.content = Content::default();
        self.version += 1;
        self.is_change_untold = true;
        MediaError::Changed
    }
}

impl File {
    /// `None` when another file takes the place of this one meanwhile.
    async fn unless_closed<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut is_closed = self.is_closed.subscribe();
        tokio::select! {
            biased;
            _ = is_closed.wait_for(|is_closed| *is_closed) => None,
            done = work => Some(done),
        }
    }

    async fn read(self: &Arc<Self>, start: u64, end: Option<u64>) -> Result<Part, MediaError> {
        let version = {
            let mut state = lock(&self.state);
            if std::mem::take(&mut state.is_change_untold) {
                return Err(MediaError::Changed);
            }
            state.version
        };
        let read = self.read_version(version, start, end).await;
        if read.as_ref().err() == Some(&MediaError::Changed) {
            lock(&self.state).is_change_untold = false;
        }
        read
    }

    async fn read_version(
        self: &Arc<Self>,
        version: u64,
        start: u64,
        end: Option<u64>,
    ) -> Result<Part, MediaError> {
        // The type is in the first chunk.
        if lock(&self.state).content.known.is_none() {
            self.chunk(0, version).await?;
        }
        let known = lock(&self.state).content.known.clone();
        let Known { mime, total, .. } = known.ok_or(MediaError::Changed)?;
        if start >= total || end.is_some_and(|end| end < start) {
            return Err(MediaError::OutOfRange);
        }
        let last = end
            .unwrap_or(start.saturating_add(OPEN_ANSWER - 1))
            .min(total - 1);
        if last - start >= MAX_ANSWER {
            return Err(MediaError::TooLarge);
        }
        let size = CHUNK as u64;
        // At most `MAX_ANSWER`.
        let mut bytes = Vec::with_capacity((last - start + 1) as usize);
        for number in start / size..=last / size {
            if number < last / size {
                self.read_ahead(number + 1, version);
            }
            let chunk = self.chunk(number, version).await?;
            // Below `CHUNK`, so they fit.
            let from = start.saturating_sub(number * size) as usize;
            let to = (last - number * size).min(size - 1) as usize;
            bytes.extend_from_slice(&chunk[from..=to]);
        }
        let next = last / size + 1;
        if next * size < total {
            self.read_ahead(next, version);
        }
        Ok(Part {
            mime,
            start,
            total,
            bytes,
        })
    }

    /// Loads a chunk that will probably be read soon, unless another one is loaded ahead now.
    fn read_ahead(self: &Arc<Self>, number: u64, version: u64) {
        let mut state = lock(&self.state);
        let is_there = state.content.kept.iter().any(|(kept, _)| *kept == number)
            || state.content.loading.contains_key(&number);
        if is_there || state.content.ahead == Some(number) || state.version != version {
            return;
        }
        let Ok(turn) = self.limits.ahead.clone().try_acquire_owned() else {
            return;
        };
        state.content.ahead = Some(number);
        let file = self.clone();
        tokio::spawn(async move {
            let _turn = turn;
            // Whoever reads it tries again, and hears of the problem.
            let _ = file.unless_closed(file.chunk(number, version)).await;
        });
    }

    /// A chunk of this version of the file, from memory or from the server.
    async fn chunk(&self, number: u64, version: u64) -> Result<Chunk, MediaError> {
        let loading = {
            let mut state = lock(&self.state);
            if state.version != version {
                return Err(MediaError::Changed);
            }
            if let Some(chunk) = state.content.chunk(number) {
                return Ok(chunk);
            }
            state.content.loading.entry(number).or_default().clone()
        };
        let loaded = loading
            .get_or_init(|| self.load(number, version))
            .await
            .clone();
        let mut state = lock(&self.state);
        let now = state.content.loading.get(&number);
        if now.is_some_and(|now| Arc::ptr_eq(now, &loading)) {
            state.content.loading.remove(&number);
        }
        loaded
    }

    async fn load(&self, number: u64, version: u64) -> Result<Chunk, MediaError> {
        let requests = &self.limits.requests;
        let _turn = requests.acquire().await.expect("it is never closed");
        let part = self.ask(number * CHUNK as u64, version).await?;
        let mut state = lock(&self.state);
        if state.version != version {
            return Err(MediaError::Changed);
        }
        let is_known = state.content.known.is_some();
        let total = match (part.status, part.total) {
            (206, Some(total)) => total,
            // The server sends the whole file, because it is not the one of our `If-Range`, or the file
            // ends before this chunk.
            (200 | 416, _) if is_known => return Err(state.change()),
            (416, _) => return Err(MediaError::OutOfRange),
            (200..=299, _) => return Err(MediaError::NoRanges),
            (status, _) => return Err(MediaError::Fetch(FetchError::Status(status))),
        };
        if let Some(known) = &state.content.known {
            let is_other_tag =
                matches!((&known.etag, &part.etag), (Some(old), Some(new)) if old != new);
            if total != known.total || is_other_tag {
                return Err(state.change());
            }
        } else {
            if total > MAX_FILE {
                return Err(MediaError::TooLarge);
            }
            state.content.known = Some(Known {
                mime: format::mime(&part.bytes).ok_or(MediaError::NotMedia)?,
                total,
                etag: part.etag,
            });
            state.size = total;
        }
        state.content.last = Some(part.final_url).filter(|url| *url != self.first);
        let chunk = Arc::new(part.bytes);
        state.content.keep(number, chunk.clone());
        Ok(chunk)
    }

    /// Asks where the last part came from. When that place is lost or has expired, or the connection
    /// breaks, it asks the first address once more.
    async fn ask(&self, start: u64, version: u64) -> Result<PartResponse, MediaError> {
        let (last, etag) = {
            let state = lock(&self.state);
            if state.version != version {
                return Err(MediaError::Changed);
            }
            let etag = state
                .content
                .known
                .as_ref()
                .and_then(|known| known.etag.clone());
            (state.content.last.clone(), etag)
        };
        let is_elsewhere = last.is_some();
        let part = self.request(last, start, etag.clone()).await;
        let is_lost = match &part {
            Ok(part) => is_elsewhere && matches!(part.status, 403 | 404 | 410),
            Err(error) => *error == MediaError::Fetch(FetchError::Network),
        };
        if !is_lost {
            return part;
        }
        // The first address did not give the tag if it only leads to the file.
        self.request(None, start, etag.filter(|_| !is_elsewhere))
            .await
    }

    /// Asks an address, or the first one, and counts what arrives.
    async fn request(
        &self,
        url: Option<Url>,
        start: u64,
        if_range: Option<String>,
    ) -> Result<PartResponse, MediaError> {
        {
            let state = lock(&self.state);
            if state.traffic + CHUNK as u64 > MAX_LOADS * state.size + MORE_TRAFFIC {
                return Err(MediaError::TooLarge);
            }
        }
        let request = PartRequest {
            url: url.unwrap_or_else(|| self.first.clone()),
            start,
            len: CHUNK,
            if_range,
        };
        let part = self.fetcher.get_part(request).await;
        let part = part.map_err(MediaError::Fetch)?;
        lock(&self.state).traffic += part.bytes.len() as u64;
        match part.fault {
            None => Ok(part),
            Some(PartFault::Unfit) => Err(MediaError::NoRanges),
            Some(PartFault::Broken(error)) => Err(MediaError::Fetch(error)),
        }
    }
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each change is whole before anything can panic.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
