//! Audio and video files, read in parts while they play. Nothing is written to the disk.
//!
//! The server is hostile: it may send another file for each part, too much, too little, or never end.
//! What it sent once must be the same when it is asked again.
//!
//! Playlists, and MP4 files that name other files, are refused, because the player of the system would
//! fetch what they name by itself.

mod format;
mod outside;
mod traffic;
mod turns;

use std::collections::HashSet;
use std::collections::hash_map::HashMap;
use std::fmt;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use sha2::{Digest, Sha256};
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

use crate::fetch::{FetchError, Fetcher, PartFault, PartRequest, PartResponse};
use outside::{EDGE, names_a_file};
use traffic::Traffic;
use turns::{Turn, Turns};

/// How much is asked from a server at a time.
const CHUNK: u64 = 512 * 1024;
/// How many chunks of a file are kept.
const KEPT: usize = 32;
/// The longest answer, and that to a request without an end.
const MAX_ANSWER: u64 = 8 << 20;
const OPEN_ANSWER: u64 = 1 << 20;
const MAX_FILE: u64 = 4 << 30;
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
pub struct Part {
    /// From the bytes, not from what the server said.
    pub mime: &'static str,
    pub start: u64,
    /// How long the whole file is.
    pub total: u64,
    pub bytes: Vec<u8>,
}

/// Without the bytes, which are too many to print.
impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Part")
            .field("mime", &self.mime)
            .field("start", &self.start)
            .field("total", &self.total)
            .field("length", &self.bytes.len())
            .finish()
    }
}

/// Why there are no bytes. The messages never contain the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    /// This load is newer than the one that is open, so whoever knows the address may open it.
    #[error("the file is not open")]
    NotOpen,
    /// A newer load took its place, it was closed, or its number was never given out. It must never be
    /// opened again.
    #[error("another file is played now")]
    Replaced,
    #[error("the server does not send parts of the file")]
    NoRanges,
    #[error("not a kind of audio or video that is played")]
    NotMedia,
    /// The file, or the range.
    #[error("too large")]
    TooLarge,
    /// So much was loaded of the file that it has to wait. Later it works again.
    #[error("too much was loaded of the file")]
    TooMuchTraffic,
    #[error("the file has no such bytes")]
    OutOfRange,
    /// All later reads of this load say so too. The next load is of the new file.
    #[error("the file is another one now")]
    Changed,
    #[error("the file could not be fetched")]
    Fetch(FetchError),
}

/// Reads one file at a time. An app has one.
///
/// Each time that the player gets a source, that is a new load, with a number from `next_load`. Any other
/// number is refused as `Replaced`, so that a high one cannot lock the player.
/// Only the highest one that was opened is read. So an old player that asks for more never takes the
/// place of a new one.
pub struct Media {
    fetcher: Arc<Fetcher>,
    shared: Arc<Shared>,
    opened: Mutex<Opened>,
}

/// Shared by all files, because one that was replaced may still be asked for a moment.
struct Shared {
    /// The lowest load that may be read. Changes only while `Media::opened` is locked.
    first: watch::Sender<u64>,
    turns: Arc<Turns>,
}

#[derive(Default)]
struct Opened {
    /// The last load that was given out.
    given: u64,
    /// That of the load `Shared::first`.
    file: Option<Arc<File>>,
    /// Why a read of this load failed. A good one does not take it back: the player asks for several
    /// parts at once, and the UI hears of the failure later.
    problem: Option<MediaError>,
    /// The last one that was read without being open.
    missing: Option<Key>,
    /// Of the files that were opened in the last hour.
    traffic: HashMap<Key, Arc<Mutex<Traffic>>>,
}

impl Media {
    pub fn new(fetcher: Arc<Fetcher>) -> Media {
        Media {
            fetcher,
            shared: Arc::new(Shared {
                // No load has the number 0.
                first: watch::Sender::new(1),
                turns: Arc::default(),
            }),
            opened: Mutex::default(),
        }
    }

    /// The number for a new load, higher than all before.
    pub fn next_load(&self) -> u64 {
        let mut opened = lock(&self.opened);
        opened.given += 1;
        opened.given
    }

    /// Whether this load was given out, and neither closed nor replaced.
    fn may_be_used(&self, opened: &Opened, load: u64) -> bool {
        (*self.shared.first.borrow()..=opened.given).contains(&load)
    }

    /// Opens a file for a load. Reads of older ones end with `Replaced`. The same file keeps what was
    /// loaded. `allowed` is the private host that the user allowed for the feed.
    ///
    /// `Replaced` when there is a newer load, this one has another file, or nobody gave out its number.
    /// Opening a load again changes nothing, because two reads can find at once that it is not open.
    pub fn open(
        &self,
        load: u64,
        key: Key,
        url: Url,
        allowed: Option<(String, u16)>,
    ) -> Result<(), MediaError> {
        let mut opened = lock(&self.opened);
        let is_same =
            |file: &&Arc<File>| file.key == key && file.first == url && file.allowed == allowed;
        let same = opened.file.as_ref().filter(is_same).cloned();
        let first = *self.shared.first.borrow();
        if load == first && same.is_some() {
            return Ok(());
        }
        if !self.may_be_used(&opened, load) || (load == first && opened.file.is_some()) {
            return Err(MediaError::Replaced);
        }
        let file = match same {
            Some(file) => file,
            None => self.new_file(&mut opened, key, url, allowed),
        };
        lock(&file.state).begin(load);
        self.shared.first.send_replace(load);
        opened.file = Some(file);
        opened.problem = None;
        opened.missing = None;
        Ok(())
    }

    fn new_file(
        &self,
        opened: &mut Opened,
        key: Key,
        url: Url,
        allowed: Option<(String, u16)>,
    ) -> Arc<File> {
        let now = Instant::now();
        opened
            .traffic
            .retain(|_, traffic| !lock(traffic).is_over(now));
        let traffic = opened.traffic.entry(key.clone());
        let traffic = traffic.or_insert_with(|| Arc::new(Mutex::new(Traffic::new(now))));
        let fetcher = match &allowed {
            // For this file alone. Any other that leads to the same host is still refused.
            Some(place) => Arc::new(Fetcher::new(HashSet::from([place.clone()]))),
            None => self.fetcher.clone(),
        };
        Arc::new(File {
            key,
            first: url,
            allowed,
            fetcher,
            shared: self.shared.clone(),
            traffic: traffic.clone(),
            state: Mutex::default(),
        })
    }

    /// Ends a load and all before it, and forgets the file with its address. Does nothing when there is a
    /// newer one, or nobody gave out its number.
    pub fn close(&self, load: u64) {
        let mut opened = lock(&self.opened);
        if self.may_be_used(&opened, load) {
            self.shared.first.send_replace(load + 1);
            opened.file = None;
            opened.problem = None;
        }
    }

    /// Reads from `start` to `end`, which is included, as in HTTP. `None` is the end of the file, but
    /// the answer is then cut to 1 MB: an index of a file must arrive whole, and is asked with its end.
    /// Needs a Tokio runtime.
    pub async fn read(
        &self,
        load: u64,
        key: &Key,
        start: u64,
        end: Option<u64>,
    ) -> Result<Part, MediaError> {
        let file = {
            let mut opened = lock(&self.opened);
            let first = *self.shared.first.borrow();
            match &opened.file {
                _ if !self.may_be_used(&opened, load) => return Err(MediaError::Replaced),
                Some(file) if load == first && file.key == *key => file.clone(),
                Some(_) if load == first => return Err(MediaError::Replaced),
                _ => {
                    opened.missing = Some(key.clone());
                    return Err(MediaError::NotOpen);
                }
            }
        };
        let read = file
            .shared
            .unless_replaced(load, file.read(load, start, end));
        let read = read.await.unwrap_or(Err(MediaError::Replaced));
        if let Err(error) = &read {
            let mut opened = lock(&self.opened);
            if *self.shared.first.borrow() == load {
                opened.problem = Some(*error);
            }
        }
        read
    }

    /// Why the last read of it that failed did so, since its newest load began.
    pub fn problem(&self, key: &Key) -> Option<MediaError> {
        let opened = lock(&self.opened);
        if opened.missing.as_ref() == Some(key) {
            return Some(MediaError::NotOpen);
        }
        let is_open = opened.file.as_ref().is_some_and(|file| file.key == *key);
        opened.problem.filter(|_| is_open)
    }
}

impl Shared {
    /// `None` when another load takes the place of this one meanwhile.
    async fn unless_replaced<T>(&self, load: u64, work: impl Future<Output = T>) -> Option<T> {
        let mut first = self.first.subscribe();
        tokio::select! {
            biased;
            _ = first.wait_for(|first| *first > load) => None,
            done = work => Some(done),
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
    shared: Arc<Shared>,
    traffic: Arc<Mutex<Traffic>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    load: Load,
    content: Content,
    /// How long the file was before it changed.
    former: Option<u64>,
}

/// What ends with a load.
#[derive(Default)]
struct Load {
    number: u64,
    /// Whether the server had another file since it began.
    has_changed: bool,
    /// The chunks that are loaded now, so that others wait for the same request.
    loading: HashMap<u64, Loading>,
    /// The last chunk that was read ahead. It is not tried again and again when that fails.
    ahead: Option<u64>,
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
    /// Each chunk that was loaded, also those that are not kept.
    seen: HashMap<u64, Seen>,
}

/// What stays known of a chunk.
struct Seen {
    /// The SHA-256.
    hash: [u8; 32],
    /// The first and the last bytes, for what lies across two chunks.
    start: Vec<u8>,
    end: Vec<u8>,
}

impl Seen {
    fn new(hash: [u8; 32], bytes: &[u8]) -> Seen {
        let edge = bytes.len().min(EDGE);
        Seen {
            hash,
            start: bytes[..edge].to_vec(),
            end: bytes[bytes.len() - edge..].to_vec(),
        }
    }
}

#[derive(Clone)]
struct Known {
    mime: &'static str,
    total: u64,
    /// `None` also when the tag tells nothing: see `File::learn`.
    etag: Option<String>,
}

type Chunk = Arc<Vec<u8>>;
/// Closed without a value when the load ended before.
type Loading = watch::Receiver<Option<Result<Chunk, MediaError>>>;

impl Content {
    /// Whether a new chunk names another file, alone or together with those beside it. Then the player
    /// never gets it, so it never has the whole name.
    fn leads_outside(&self, number: u64, bytes: &[u8]) -> bool {
        let is_mp4 = self
            .known
            .as_ref()
            .is_some_and(|known| known.mime.ends_with("/mp4"));
        if !is_mp4 {
            return false;
        }
        let before = number
            .checked_sub(1)
            .and_then(|before| self.seen.get(&before));
        let before = before.map_or(&[][..], |seen| &seen.end);
        let after = self.seen.get(&(number + 1));
        let after = after.map_or(&[][..], |seen| &seen.start);
        let Seen { start, end, .. } = Seen::new([0; 32], bytes);
        // The whole chunk is too long to be copied.
        [bytes, &[before, &start].concat(), &[&end, after].concat()]
            .into_iter()
            .any(names_a_file)
    }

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

impl Load {
    fn loading(&self, number: u64) -> Option<Loading> {
        let loading = self.loading.get(&number)?;
        // Not one that ended in a panic.
        loading.has_changed().is_ok().then(|| loading.clone())
    }
}

impl State {
    /// The requests of the old load end with it.
    fn begin(&mut self, number: u64) {
        self.load = Load {
            number,
            ..Load::default()
        };
    }

    /// Whether a read of this load may go on. Asked after each wait.
    fn check(&self, load: u64) -> Result<(), MediaError> {
        if self.load.number != load {
            return Err(MediaError::Replaced);
        }
        match self.load.has_changed {
            true => Err(MediaError::Changed),
            false => Ok(()),
        }
    }

    /// Forgets the file that the server had.
    fn change(&mut self) -> MediaError {
        let old = std::mem::take(&mut self.content);
        self.former = old.known.map(|known| known.total);
        self.load = Load {
            number: self.load.number,
            has_changed: true,
            ..Load::default()
        };
        MediaError::Changed
    }
}

impl File {
    async fn read(
        self: &Arc<Self>,
        load: u64,
        start: u64,
        end: Option<u64>,
    ) -> Result<Part, MediaError> {
        let read = self.shared.turns.next_read();
        // The type is in the first chunk.
        if lock(&self.state).content.known.is_none() {
            self.chunk(0, load, read).await?;
        }
        let known = {
            let state = lock(&self.state);
            state.check(load)?;
            state.content.known.clone()
        };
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
        // At most `MAX_ANSWER`.
        let length = (last - start + 1) as usize;
        let _memory = self.shared.turns.memory(read, length as u64).await;
        // Shared, and copied only when all are there: very many reads may wait for the same ones.
        let mut chunks = Vec::new();
        for number in start / CHUNK..=last / CHUNK {
            if number < last / CHUNK {
                self.read_ahead(number + 1, load);
            }
            chunks.push(self.chunk(number, load, read).await?);
        }
        let next = last / CHUNK + 1;
        if next * CHUNK < total {
            self.read_ahead(next, load);
        }
        let mut bytes = Vec::with_capacity(length);
        for (number, chunk) in (start / CHUNK..).zip(chunks) {
            // Below `CHUNK`, so they fit.
            let from = start.saturating_sub(number * CHUNK) as usize;
            let to = (last - number * CHUNK).min(CHUNK - 1) as usize;
            bytes.extend_from_slice(&chunk[from..=to]);
        }
        Ok(Part {
            mime,
            start,
            total,
            bytes,
        })
    }

    /// Loads a chunk that will probably be read soon, unless the server has enough to do.
    fn read_ahead(self: &Arc<Self>, number: u64, load: u64) {
        let mut state = lock(&self.state);
        let content = &state.content;
        let is_there = content.kept.iter().any(|(kept, _)| *kept == number)
            || state.load.loading(number).is_some();
        if is_there || state.load.ahead == Some(number) || state.check(load).is_err() {
            return;
        }
        if let Some(turn) = self.shared.turns.ahead() {
            state.load.ahead = Some(number);
            // Whoever reads it tries again, and hears of the problem.
            self.start(&mut state, number, load, turn);
        }
    }

    /// A chunk for a read, from memory or from the server.
    async fn chunk(
        self: &Arc<Self>,
        number: u64,
        load: u64,
        read: u64,
    ) -> Result<Chunk, MediaError> {
        let mut place = None;
        let mut loading = loop {
            let mut changed = pin!(self.shared.turns.changed());
            // Before looking, so that no change is missed.
            changed.as_mut().enable();
            {
                let mut state = lock(&self.state);
                state.check(load)?;
                if let Some(chunk) = state.content.chunk(number) {
                    return Ok(chunk);
                }
                if let Some(loading) = state.load.loading(number) {
                    break loading;
                }
                let place = place.get_or_insert_with(|| self.shared.turns.wait(read));
                if let Some(turn) = place.start() {
                    break self.start(&mut state, number, load, turn);
                }
            }
            changed.await;
        };
        drop(place);
        let loaded = loading.wait_for(Option::is_some).await;
        let loaded = loaded.ok().and_then(|loaded| loaded.clone());
        // Only a panic ends it without a result while this load goes on.
        loaded.unwrap_or(Err(MediaError::Fetch(FetchError::Network)))
    }

    /// Loads a chunk beside the reads, which may end before it.
    fn start(self: &Arc<Self>, state: &mut State, number: u64, load: u64, turn: Turn) -> Loading {
        let (done, loading) = watch::channel(None);
        state.load.loading.insert(number, loading.clone());
        let file = self.clone();
        tokio::spawn(async move {
            let loaded = file.shared.unless_replaced(load, file.load(number, load));
            let Some(loaded) = loaded.await else {
                return;
            };
            {
                let mut state = lock(&file.state);
                // A newer load may have asked for the same one.
                if state.load.number == load {
                    state.load.loading.remove(&number);
                }
            }
            // First, so that whoever hears of the result finds room.
            drop(turn);
            done.send_replace(Some(loaded));
        });
        loading
    }

    async fn load(&self, number: u64, load: u64) -> Result<Chunk, MediaError> {
        let part = self.ask(number * CHUNK, load).await?;
        let hash = Sha256::digest(&part.bytes).into();
        let mut state = lock(&self.state);
        state.check(load)?;
        self.learn(&mut state, &part)?;
        match state.content.seen.get(&number) {
            Some(seen) if seen.hash != hash => return Err(state.change()),
            Some(_) => {}
            None if state.content.leads_outside(number, &part.bytes) => {
                return Err(MediaError::NotMedia);
            }
            None => {
                let seen = Seen::new(hash, &part.bytes);
                state.content.seen.insert(number, seen);
            }
        }
        state.content.last = Some(part.final_url).filter(|url| *url != self.first);
        let chunk = Arc::new(part.bytes);
        state.content.keep(number, chunk.clone());
        Ok(chunk)
    }

    /// Checks that a part is of the file that is known, or learns what the file is from its first part.
    fn learn(&self, state: &mut State, part: &PartResponse) -> Result<(), MediaError> {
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
                matches!((&known.etag, &part.etag), (Some(old), Some(new)) if !is_same(old, new));
            if total != known.total || is_other_tag {
                return Err(state.change());
            }
            return Ok(());
        }
        if total > MAX_FILE {
            return Err(MediaError::TooLarge);
        }
        state.content.known = Some(Known {
            mime: format::mime(&part.bytes).ok_or(MediaError::NotMedia)?,
            total,
            // Several servers behind one name can have a tag each for the same file, which would then
            // never play. So after a change that left the length as it was, only the hashes count.
            etag: part.etag.clone().filter(|_| state.former != Some(total)),
        });
        lock(&self.traffic).set_size(total);
        Ok(())
    }

    /// Asks where the last part came from. When that place refuses, because it was only for some time, or
    /// the connection breaks, it asks the first address once more.
    async fn ask(&self, start: u64, load: u64) -> Result<PartResponse, MediaError> {
        let (last, etag) = {
            let state = lock(&self.state);
            state.check(load)?;
            let known = state.content.known.as_ref();
            let etag = known.and_then(|known| known.etag.clone());
            (state.content.last.clone(), etag)
        };
        let is_elsewhere = last.is_some();
        let part = self.request(last, start, etag.clone()).await;
        let is_lost = match &part {
            // Not when the file is shorter now, or the server wants a pause.
            Ok(part) => {
                is_elsewhere
                    && matches!(part.status, 400..=499)
                    && !matches!(part.status, 416 | 429)
            }
            Err(error) => *error == MediaError::Fetch(FetchError::Network),
        };
        if !is_lost {
            return part;
        }
        // The first address did not give the tag if it only leads to the file.
        self.request(None, start, etag.filter(|_| !is_elsewhere))
            .await
    }

    /// Asks an address, or the first one. A whole chunk counts before, and what did not come is given back.
    async fn request(
        &self,
        url: Option<Url>,
        start: u64,
        if_range: Option<String>,
    ) -> Result<PartResponse, MediaError> {
        if !lock(&self.traffic).take(CHUNK, Instant::now()) {
            return Err(MediaError::TooMuchTraffic);
        }
        let request = PartRequest {
            url: url.unwrap_or_else(|| self.first.clone()),
            start,
            len: CHUNK as usize,
            if_range,
        };
        let part = self.fetcher.get_part(request).await;
        let part = part.map_err(MediaError::Fetch)?;
        // Only a part that fits tells how much came, also when it broke off.
        if part.status == 206 && part.fault != Some(PartFault::Unfit) {
            lock(&self.traffic).give_back(CHUNK.saturating_sub(part.bytes.len() as u64));
        }
        match part.fault {
            None => Ok(part),
            Some(PartFault::Unfit) => Err(MediaError::NoRanges),
            Some(PartFault::Broken(error)) => Err(MediaError::Fetch(error)),
        }
    }
}

/// Whether two tags are of the same file. A weak one says that it may differ in what does not matter,
/// and some servers send now one kind and now the other.
fn is_same(a: &str, b: &str) -> bool {
    a.trim_start_matches("W/") == b.trim_start_matches("W/")
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each change is whole before anything can panic.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    use super::*;

    /// A script can start very many reads that wait for a slow server.
    #[tokio::test]
    async fn reads_that_wait_share_what_they_have() {
        const READS: usize = 1_500;
        let server = MockServer::start().await;
        let answer = |request: &Request| {
            // The second chunk does not come while the test runs.
            let (start, end, delay) = match request.headers["range"].to_str().unwrap() {
                "bytes=0-524287" => (0, CHUNK - 1, 0),
                _ => (CHUNK, 2 * CHUNK - 1, 3_600),
            };
            let range = format!("bytes {start}-{end}/{}", 2 * CHUNK);
            let mut bytes = b"ID3\x04".to_vec();
            bytes.resize(CHUNK as usize, 0);
            ResponseTemplate::new(206)
                .insert_header("content-range", range)
                .set_body_bytes(bytes)
                .set_delay(Duration::from_secs(delay))
        };
        Mock::given(any()).respond_with(answer).mount(&server).await;
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let fetcher = Fetcher::new(HashSet::from([place]));
        let media = Arc::new(Media::new(Arc::new(fetcher)));
        let key = Key {
            article: Uuid::nil(),
            item: Item::Episode,
            hash: 0,
        };
        let load = media.next_load();
        let url = server.uri().parse().unwrap();
        media.open(load, key.clone(), url, None).unwrap();
        media.read(load, &key, 0, Some(9)).await.unwrap();

        for _ in 0..READS {
            let (media, key) = (media.clone(), key.clone());
            tokio::spawn(async move { media.read(load, &key, 0, None).await });
        }
        // Each goes on until it waits for the second chunk. At least one does so in each round.
        for _ in 0..READS {
            tokio::task::yield_now().await;
        }
        let file = lock(&media.opened).file.clone().unwrap();
        let state = lock(&file.state);
        let [(0, chunk)] = &state.content.kept[..] else {
            panic!("only the first chunk came");
        };
        assert_eq!(Arc::strong_count(chunk), 1 + READS);
    }
}
