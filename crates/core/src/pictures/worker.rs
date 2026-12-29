//! Fetches icons and pictures after a refresh, and keeps their small copies.
//!
//! One run does all that is due: icons first, then the pictures of articles. It asks each host with
//! care, and a refresh goes first. What the user looks at has a run of its own, which goes before that, with its
//! own limits. A failure counts for a site only when somebody else answered
//! meanwhile, because otherwise this computer may be offline.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{sleep, sleep_until};
use url::Url;
use uuid::Uuid;

use super::find::{icon_links, picture_in_head};
use super::small::{self, Small};
use super::{FileKey, file_name};
use crate::extract::metadata::same_site;
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::images::format::inspect;
use crate::images::{Image, ImageError, remove_unknown, write};
use crate::pipeline::{Host, Pace, blocking, has_come, is_paused};
use crate::store::pictures::{From, Full, IconJob, Outcome, Purpose, ThumbnailJob};
use crate::store::{ContentSource, FetchState, Store, StoreError};

/// How many jobs run at a time, and how many while a refresh asks feeds. Each asks one after the other.
const AT_ONCE: usize = 4;
const IN_REFRESH: usize = 1;
/// How many requests run at a time for each host.
const FOR_HOST: usize = 2;
/// For an icon, with the home page.
const FOR_ICON: usize = 5;
const MAX_PICTURE: usize = 1_000_000;
const MAX_HEAD: usize = 512 * 1024;
/// A usual one has 9 KB.
const MAX_THUMBNAIL: usize = 40_000;
/// About 450 MB.
const MOST_THUMBNAILS: usize = 50_000;
const KEPT_FOR: SignedDuration = SignedDuration::from_hours(30 * 24);
/// The least time between two calls of `news`, and the same for what is in view, where somebody waits.
const TELL: Duration = Duration::from_secs(10);
const TELL_IN_VIEW: Duration = Duration::from_millis(500);
/// How many cards may be in view. A window of 3,200 pixels shows as many.
pub const MOST_IN_VIEW: usize = 50;
/// The most requests for one article: its page and the picture there, or three pictures.
const FOR_ARTICLE: usize = 3;
/// How long what is in view asks nothing of a host that had a problem and named no time.
const LEFT_ALONE: Duration = Duration::from_mins(15);
/// How long what failed is left alone while its card is in view.
const VIEW_WAIT: SignedDuration = SignedDuration::from_hours(1);

/// When so many hosts are silent, only `PROBES` others are asked until one answers.
const SILENT: usize = 3;
/// How many others are asked then, one after the other, to find out whether there is a network.
const PROBES: usize = 2;
/// How long before a request an answer of somebody else may be to say that there was a network.
const WITNESS: SignedDuration = SignedDuration::from_secs(60);
/// No request takes so long, so the computer slept.
const SLEPT: SignedDuration = SignedDuration::from_secs(90);
/// After so many failures in a row, each for another feed, a host is not asked for others either.
const BROKEN: usize = 3;
/// How many silent hosts are remembered. A feed can name new ones each day.
const MOST_SILENT: usize = 1_000;

/// The icons of feeds and the pictures of articles. An app has one.
pub struct Pictures {
    tools: Arc<Tools>,
    /// What is due after a refresh.
    background: Lane,
    /// What the user looks at.
    in_view: Lane,
    /// The cards on the screen, from top to bottom.
    view: Mutex<Vec<Uuid>>,
}

/// Has one run at a time.
struct Lane {
    in_view: bool,
    /// The least time between two calls of `news`. None in tests.
    tell: Duration,
    calls: Mutex<Calls>,
    /// Told of each call while a run goes on.
    called: Notify,
}

struct Tools {
    folder: PathBuf,
    store: Arc<Store>,
    /// Only for public addresses.
    fetcher: Arc<Fetcher>,
    pace: Arc<Pace>,
    now: Box<dyn Fn() -> Timestamp + Send + Sync>,
    places: Arc<Places>,
    /// The hosts of which what is in view asks nothing for a while, because they had a problem and named no time.
    /// Each rest is a run, so a run cannot remember it.
    left_alone: Mutex<HashMap<Host, LeftAlone>>,
}

#[derive(Default)]
struct Calls {
    is_running: bool,
    /// Whether there may be more to do since the jobs were listed.
    is_called: bool,
    last_news: Option<Instant>,
    /// Hosts that did not answer when they were asked last. They are asked after the others. With the last
    /// answer of anybody before that, if there was a network then.
    silent: HashMap<Host, Option<Timestamp>>,
    /// Feeds for which a host failed, until they get a picture in a later run. They come after the others,
    /// which may need the same host before it is closed for all.
    failed: HashSet<Uuid>,
}

impl Calls {
    /// Whether the host of a job did not answer when it was asked last.
    fn was_silent(&self, host: &Option<Host>) -> bool {
        host.as_ref()
            .is_some_and(|host| self.silent.contains_key(host))
    }
}

impl Pictures {
    /// `folder` is made when the first picture arrives. Nothing else may keep files there. `fetcher`
    /// must reach no private address, because strangers choose what is asked.
    pub fn new(
        folder: PathBuf,
        store: Arc<Store>,
        fetcher: Arc<Fetcher>,
        pace: Arc<Pace>,
    ) -> Pictures {
        Pictures {
            tools: Arc::new(Tools {
                folder,
                store,
                fetcher,
                pace,
                now: Box::new(Timestamp::now),
                places: Arc::default(),
                left_alone: Mutex::default(),
            }),
            background: Lane::new(false, TELL),
            in_view: Lane::new(true, TELL_IN_VIEW),
            view: Mutex::default(),
        }
    }

    /// Does all that waits, and looks for jobs again while there may be more. `news` is called
    /// at most every 10 seconds when there are new pictures. A second call while one runs ends at once,
    /// and the first one also does what came since. Nothing is asked while files cannot be written.
    pub async fn work(&self, news: impl Fn()) -> Result<(), StoreError> {
        self.work_in(&self.background, news).await
    }

    /// The user looks at these cards now, from top to bottom, of which the first 50 count. What was in view before
    /// is forgotten. Tells whether `work_in_view` has to be called: a run that goes on takes them by itself.
    pub fn see(&self, cards: &[Uuid]) -> bool {
        let cards = &cards[..cards.len().min(MOST_IN_VIEW)];
        *self.view() = cards.to_vec();
        !self.in_view.is_told(&mut self.in_view.calls()) && !cards.is_empty()
    }

    /// Like `work`, for the pictures of the cards in view, before all else. `news` is called at most every half a
    /// second.
    pub async fn work_in_view(&self, news: impl Fn()) -> Result<(), StoreError> {
        self.work_in(&self.in_view, news).await
    }

    async fn work_in(&self, lane: &Lane, news: impl Fn()) -> Result<(), StoreError> {
        let Some(mut running) = Running::start(lane) else {
            return Ok(());
        };
        let mut teller = Teller {
            lane,
            news,
            is_news: false,
        };
        loop {
            let result = self.run(&mut teller).await;
            // Also after an error, because the pictures are there. A call starts the next run at once, and the
            // news waits for its time there.
            while teller.is_news && !lane.calls().is_called {
                tokio::select! {
                    () = sleep_until(teller.next().into()) => teller.tell(),
                    () = lane.called.notified() => {}
                }
            }
            match running.end() {
                Some(again) => running = again,
                None => return result,
            }
        }
    }

    async fn run(&self, teller: &mut Teller<'_, impl Fn()>) -> Result<(), StoreError> {
        let mut run = Run::new(self, teller.lane)?;
        while run.look(teller).await? {}
        blocking(|| run.settle(true))
    }

    /// A small copy. `None` when it is not there, or is not what we wrote. It blocks.
    pub fn read(&self, file: FileKey) -> Option<Image> {
        let bytes = fs::read(self.tools.path(file)).ok()?;
        let is_whole = Sha256::digest(&bytes)[..] == file;
        let (mime, _) = inspect(&bytes).filter(|_| is_whole)?;
        let bytes = Arc::new(bytes);
        Some(Image { mime, bytes })
    }

    /// Forgets what is too old or too much, and what has lost its file, so that it is loaded again. Deletes
    /// the files that nobody names. Meant for once a day. It blocks.
    pub fn clean(&self, now: Timestamp) -> Result<(), ImageError> {
        let Tools { store, folder, .. } = &*self.tools;
        let left = store.expire_pictures(now - KEPT_FOR, MOST_THUMBNAILS)?;
        // Only now, because a file is there before its row.
        let there = names(folder)?;
        let is_gone = |file: &&FileKey| !there.contains(&file_name(**file));
        let gone: HashSet<_> = left.iter().filter(is_gone).copied().collect();
        if !gone.is_empty() {
            store.forget_files(&gone)?;
        }
        Ok(remove_unknown(folder, left, now)?)
    }

    fn view(&self) -> MutexGuard<'_, Vec<Uuid>> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Lane {
    fn new(in_view: bool, tell: Duration) -> Lane {
        Lane {
            in_view,
            tell,
            calls: Mutex::default(),
            called: Notify::new(),
        }
    }

    fn calls(&self) -> MutexGuard<'_, Calls> {
        // Each change is whole before anything can panic.
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells a run that goes on that there may be more to do. False when there is none.
    fn is_told(&self, calls: &mut Calls) -> bool {
        calls.is_called = calls.is_running;
        if calls.is_running {
            self.called.notify_one();
        }
        calls.is_running
    }
}

/// What all runs ask for now, so that together they keep to the places of each host.
#[derive(Default)]
struct Places {
    taken: Mutex<Taken>,
    /// Told whenever somebody who waits may have a place now.
    changed: Notify,
}

#[derive(Default)]
struct Taken {
    /// How many requests of all runs there are for each host.
    hosts: HashMap<Host, usize>,
    articles: HashSet<Uuid>,
    view_waits: ViewWaits,
}

/// What the background leaves to the pictures in view that wait to start.
#[derive(Clone, PartialEq, Eq)]
enum ViewWaits {
    /// They wait for these hosts, for example because one is slow. Others are free.
    For(HashSet<Host>),
    /// As many run as may, so that the next one starts as soon as one ends.
    ForAny,
}

impl Default for ViewWaits {
    fn default() -> ViewWaits {
        ViewWaits::For(HashSet::new())
    }
}

impl Places {
    fn taken(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the background wait, or go on.
    fn view_waits(&self, waits: ViewWaits) {
        let before = std::mem::replace(&mut self.taken().view_waits, waits.clone());
        let frees = match (&before, &waits) {
            (ViewWaits::ForAny, ViewWaits::For(_)) => true,
            (ViewWaits::For(before), ViewWaits::For(now)) => !before.is_subset(now),
            (_, ViewWaits::ForAny) => false,
        };
        // Only then, because it wakes the caller too.
        if frees {
            self.changed.notify_waiters();
        }
    }

    /// `None` while another run asks for the same article.
    fn article(self: &Arc<Self>, article: Uuid) -> Option<Article> {
        let is_free = self.taken().articles.insert(article);
        is_free.then(|| Article {
            places: self.clone(),
            article,
        })
    }
}

/// Keeps the other run from asking for the same article until it is dropped.
struct Article {
    places: Arc<Places>,
    article: Uuid,
}

impl Drop for Article {
    fn drop(&mut self) {
        self.places.taken().articles.remove(&self.article);
        self.places.changed.notify_waiters();
    }
}

/// Lets the background go on when a run for what is in view ends, or is given up.
struct ViewFirst(Arc<Places>);

impl Drop for ViewFirst {
    fn drop(&mut self) {
        self.0.view_waits(ViewWaits::default());
    }
}

impl Tools {
    fn path(&self, file: FileKey) -> PathBuf {
        self.folder.join(file_name(file))
    }

    /// Whether there is room on the disk for a few pictures. Otherwise others would be asked in vain,
    /// after each refresh.
    fn can_write(&self) -> bool {
        let trial = self.folder.join(format!("{}.tmp", Uuid::now_v7()));
        let write = || -> io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            fs::write(&trial, [1; AT_ONCE * MAX_THUMBNAIL])
        };
        let can_write = write().is_ok();
        let _ = fs::remove_file(&trial);
        can_write
    }
}

/// Lets the next call run when it ends, or is given up.
struct Running<'a> {
    lane: &'a Lane,
    has_ended: bool,
}

impl<'a> Running<'a> {
    /// `None` while another one runs, which is told.
    fn start(lane: &'a Lane) -> Option<Self> {
        let mut calls = lane.calls();
        if lane.is_told(&mut calls) {
            return None;
        }
        calls.is_running = true;
        let has_ended = false;
        Some(Running { lane, has_ended })
    }

    /// Ends, unless somebody called meanwhile. In one step, so that no call is lost.
    fn end(mut self) -> Option<Self> {
        let mut calls = self.lane.calls();
        if std::mem::take(&mut calls.is_called) {
            drop(calls);
            return Some(self);
        }
        calls.is_running = false;
        drop(calls);
        self.has_ended = true;
        None
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if !self.has_ended {
            self.lane.calls().is_running = false;
        }
    }
}

/// Tells the caller of new pictures, but not too often.
struct Teller<'a, F> {
    lane: &'a Lane,
    news: F,
    is_news: bool,
}

impl<F: Fn()> Teller<'_, F> {
    /// When it may tell again.
    fn next(&self) -> Instant {
        let last = self.lane.calls().last_news;
        last.map_or_else(Instant::now, |last| last + self.lane.tell)
    }

    fn tell(&mut self) {
        self.is_news = false;
        self.lane.calls().last_news = Some(Instant::now());
        (self.news)();
    }
}

#[derive(Clone)]
enum Job {
    Icon(IconJob),
    Thumbnail(ThumbnailJob),
}

/// Tells one job from the others of a run.
#[derive(PartialEq, Eq, Hash)]
enum JobKey {
    /// With the picture that the feed names.
    Icon(Uuid, Url, Option<Url>),
    Thumbnail {
        article: Uuid,
        of_page: bool,
        asks_page: bool,
        version: i64,
    },
}

impl Job {
    fn is_icon(&self) -> bool {
        matches!(self, Job::Icon(_))
    }

    fn article(&self) -> Option<Uuid> {
        match self {
            Job::Icon(_) => None,
            Job::Thumbnail(job) => Some(job.article),
        }
    }

    fn feed(&self) -> Uuid {
        match self {
            Job::Icon(job) => job.feed,
            Job::Thumbnail(job) => job.feed,
        }
    }

    fn key(&self) -> JobKey {
        match self {
            Job::Icon(job) => JobKey::Icon(job.feed, job.site.clone(), job.offered.clone()),
            Job::Thumbnail(job) => JobKey::Thumbnail {
                article: job.article,
                of_page: job.source == ContentSource::Page,
                asks_page: matches!(job.from, From::Page(_)),
                version: job.version,
            },
        }
    }

    /// The host that is asked first. `None` when there is nobody to ask.
    fn first_host(&self) -> Option<Host> {
        let first = match self {
            Job::Icon(job) if job.offered.is_some() && (job.offered_first || job.no_pages) => {
                job.offered.as_ref()
            }
            Job::Icon(job) => (!job.no_pages).then_some(&job.site),
            Job::Thumbnail(job) => match &job.from {
                From::Pictures(pictures) => pictures.first(),
                From::Page(page) => Some(page),
            },
        };
        first.map(Host::of)
    }
}

/// How a job ended.
enum Found {
    Is(Outcome),
    /// Somebody could not be asked now. The next run tries again.
    PutOff,
    Unreached(Unreached),
}

/// A host that did not answer, for which this computer may be the reason.
#[derive(Clone)]
struct Unreached {
    host: Host,
    start: Timestamp,
    end: Timestamp,
    /// When anybody outside had answered, as far as was known at the start.
    known: Option<Timestamp>,
}

/// Why a host did not answer.
#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Host,
    /// There was a network a moment before.
    Unclear,
    /// This computer was offline, or slept.
    Ours,
}

impl Unreached {
    /// `last_answer` is when anybody outside answered. Without one from before the host was asked it says
    /// nothing: the network may have come back since.
    fn fault(&self, last_answer: Option<Timestamp>) -> Fault {
        let took = self.end.duration_since(self.start);
        if took.is_negative() || took > SLEPT {
            return Fault::Ours;
        }
        let since_start = |at: Timestamp| at.duration_since(self.start);
        if self.known.is_none_or(|at| since_start(at) < -WITNESS) {
            return Fault::Ours;
        }
        match last_answer {
            Some(at) if !since_start(at).is_negative() => Fault::Host,
            _ => Fault::Unclear,
        }
    }
}

/// Why no job can start now, although some wait.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blocked {
    /// By what another run does.
    ByOthers,
    /// What was in view in the last minute was enough, for so long.
    ByMinute(SignedDuration),
}

/// A job that may start, with its place at the host that it asks first.
struct Next {
    job: Job,
    place: Option<Place>,
    /// `None` for an icon.
    article: Option<Article>,
}

/// Does what is due, each job once.
struct Run<'a> {
    pictures: &'a Pictures,
    lane: &'a Lane,
    room: Arc<Room>,
    began: Timestamp,
    tried: HashSet<JobKey>,
    /// Those that nobody has explained yet: no answer came since.
    unreached: Vec<(Job, Unreached)>,
    /// Whether a job failed because this computer was offline, and the network is back.
    was_offline: bool,
    /// Whether the disk was found to have room.
    can_write: bool,
    blocked: Option<Blocked>,
}

impl<'a> Run<'a> {
    fn new(pictures: &'a Pictures, lane: &'a Lane) -> Result<Self, StoreError> {
        let (store, now) = (&pictures.tools.store, Timestamp::now());
        // `Pace` forgets them when the app ends. As in a refresh, a state that cannot be read keeps nobody
        // from asking.
        let paused = blocking(|| -> Result<HashSet<Host>, StoreError> {
            let paused = store.pauses()?.into_iter().filter(|&(_, until)| {
                let state = FetchState {
                    paused_until: Some(until),
                    ..FetchState::default()
                };
                is_paused(&state, now)
            });
            Ok(paused.map(|(url, _)| Host::of(&url)).collect())
        })?;
        Ok(Run {
            room: Arc::new(Room {
                tools: pictures.tools.clone(),
                paused,
                asked: Mutex::default(),
                in_view: lane.in_view,
            }),
            began: pictures.tools.now(),
            pictures,
            lane,
            tried: HashSet::new(),
            unreached: vec![],
            was_offline: false,
            can_write: false,
            blocked: None,
        })
    }

    /// Lists the jobs and does them. Whether there may be more now: a feed has only a few pages in the list
    /// at a time, somebody may have called, and icons may have waited for a sign of a network.
    async fn look(&mut self, teller: &mut Teller<'_, impl Fn()>) -> Result<bool, StoreError> {
        let tools = self.pictures.tools.clone();
        let before = self.room.asked().pages;
        // From here on, a call may be about something that the lists do not have.
        self.lane.calls().is_called = false;
        if !self.lane.in_view {
            let icons = blocking(|| tools.store.icon_jobs(tools.now()))?;
            self.do_all(icons.into_iter().map(Job::Icon).collect(), teller)
                .await?;
            if self.room.asked().is_over {
                return Ok(false);
            }
        }
        let was_silent = self.is_silent(true);
        let thumbnails = blocking(|| self.thumbnails())?;
        self.do_all(thumbnails, teller).await?;
        // A refresh may have heard somebody while no job ended.
        blocking(|| self.settle(false))?;
        let is_called = self.lane.calls().is_called;
        if is_called && self.was_offline {
            // This run would not ask them again. The next one starts at once, because of the call.
            return Ok(false);
        }
        // Somebody answered since then, so the other icons have their turn.
        let is_back = was_silent && !self.is_silent(true);
        let asked = self.room.asked();
        Ok(!asked.is_over && (is_called || is_back || asked.pages > before))
    }

    fn thumbnails(&self) -> Result<Vec<Job>, StoreError> {
        let tools = &self.pictures.tools;
        let jobs = if self.lane.in_view {
            let view = self.pictures.view().clone();
            tools.store.jobs_in_view(&view, self.since(), tools.now())?
        } else {
            tools.store.thumbnail_jobs(self.began, tools.now())?
        };
        Ok(jobs.into_iter().map(Job::Thumbnail).collect())
    }

    /// Those that this run has not tried, in the order in which they start.
    fn in_order(&self, jobs: Vec<Job>) -> VecDeque<(Option<Host>, Job)> {
        let mut jobs: Vec<_> = (jobs.into_iter())
            .filter(|job| !self.tried.contains(&job.key()))
            .map(|job| (job.first_host(), job))
            .collect();
        let calls = self.lane.calls();
        jobs.sort_by_key(|(host, job)| {
            (calls.was_silent(host), calls.failed.contains(&job.feed()))
        });
        jobs.into()
    }

    /// Whether the user looks at something else now, which this run can take up. Otherwise the next one does.
    fn takes_view(&self) -> bool {
        self.lane.in_view
            && !self.was_offline
            && !self.room.asked().is_over
            && std::mem::take(&mut self.lane.calls().is_called)
    }

    async fn do_all(
        &mut self,
        jobs: Vec<Job>,
        teller: &mut Teller<'_, impl Fn()>,
    ) -> Result<(), StoreError> {
        let mut waiting = self.in_order(jobs);
        let Some((_, first)) = waiting.front() else {
            return Ok(());
        };
        let is_icon = first.is_icon();
        if !self.can_write {
            self.can_write = blocking(|| self.pictures.tools.can_write());
            if !self.can_write {
                self.room.stop();
                return Ok(());
            }
        }
        let mut running = JoinSet::new();
        let mut probes = PROBES;
        let places = self.pictures.tools.places.clone();
        let _first = self.lane.in_view.then(|| ViewFirst(places.clone()));
        loop {
            let mut changed = std::pin::pin!(places.changed.notified());
            // Before looking, so that no change is missed.
            changed.as_mut().enable();
            self.blocked = None;
            // Also while requests for the view before still run, because one may take long.
            if self.takes_view() {
                waiting = self.in_order(blocking(|| self.thumbnails())?);
            }
            // Before the next job: a timer is late by a moment, and one job after the other may end meanwhile.
            if teller.is_news && teller.next() <= Instant::now() {
                teller.tell();
            }
            let is_silent = self.is_silent(is_icon);
            let most = if !is_silent {
                probes = PROBES;
                self.most()
            } else if running.is_empty() && probes > 0 {
                probes -= 1;
                self.bring_probe(&mut waiting);
                1
            } else {
                0
            };
            while running.len() < most
                && let Some(next) = blocking(|| self.next(&mut waiting, running.len(), teller))?
            {
                let Next {
                    job,
                    place,
                    article,
                } = next;
                let asker = Asker {
                    room: self.room.clone(),
                    feed: job.feed(),
                    article: job.article(),
                    place,
                    tried: vec![],
                    misses: Misses::default(),
                };
                running.spawn(async move {
                    let found = asker.find(&job).await;
                    (job, found, article)
                });
            }
            if self.lane.in_view {
                places.view_waits(match self.blocked {
                    Some(Blocked::ByMinute(_)) => ViewWaits::default(),
                    _ if running.len() >= AT_ONCE && !waiting.is_empty() => ViewWaits::ForAny,
                    _ => ViewWaits::For(
                        waiting
                            .iter()
                            .filter_map(|(host, _)| host.clone())
                            .collect(),
                    ),
                });
            }
            if running.is_empty() && is_silent && self.blocked.is_some() {
                // Nobody was asked.
                probes += 1;
            }
            if running.is_empty() && self.blocked.is_none() {
                // Nobody showed that there is a network. After the icons, the thumbnails still may.
                if !is_icon && is_silent {
                    self.room.stop();
                }
                return Ok(());
            }
            let next_minute = match self.blocked {
                Some(Blocked::ByMinute(wait)) => wait.unsigned_abs(),
                _ => Duration::ZERO,
            };
            tokio::select! {
                ended = running.join_next(), if !running.is_empty() => {
                    // After a panic the job counts as tried, and the next run has it again. The article is free
                    // only when the outcome is stored.
                    if let Some(Ok((job, found, _article))) = ended {
                        // Nobody was asked, for example because the day of the feed is full.
                        if matches!(found, Found::PutOff) {
                            probes = PROBES.min(probes + 1);
                        }
                        blocking(|| self.end(job, found, teller))?;
                    }
                }
                () = sleep_until(teller.next().into()), if teller.is_news => teller.tell(),
                () = changed, if self.blocked == Some(Blocked::ByOthers) => {}
                () = self.lane.called.notified(), if self.lane.in_view || self.blocked.is_some() => {}
                () = sleep(next_minute), if !next_minute.is_zero() => {}
            }
            if let Some(error) = self.room.asked().error.take() {
                return Err(error);
            }
        }
    }

    /// What failed since then is left alone.
    fn since(&self) -> Timestamp {
        match self.lane.in_view {
            // Each time the user rests is a run, and scrolling up and down would use up all tries in seconds.
            true => self.pictures.tools.now() - VIEW_WAIT,
            false => self.began,
        }
    }

    /// How many jobs may run now.
    fn most(&self) -> usize {
        if !self.lane.in_view && self.pictures.tools.pace.is_refreshing() {
            IN_REFRESH
        } else {
            AT_ONCE
        }
    }

    /// Whether so many hosts are silent that this computer may be offline. Icons and thumbnails each find that
    /// out, so that dead sites do not end the thumbnails.
    fn is_silent(&self, is_icon: bool) -> bool {
        let unreached = self.unreached.iter();
        let unreached = unreached.filter(|(job, _)| job.is_icon() == is_icon);
        let hosts = unreached.map(|(_, unreached)| &unreached.host);
        hosts.collect::<HashSet<_>>().len() >= SILENT
    }

    /// Moves a job to the front that may show that there is a network: the last one that can be asked, and whose
    /// host and feed are not known to be silent. From the other end, because the silent ones stood at the front.
    /// Feeds that failed before stand there too, and are taken only when there is no other.
    fn bring_probe(&self, waiting: &mut VecDeque<(Option<Host>, Job)>) {
        let feeds: HashSet<_> = self.unreached.iter().map(|(job, _)| job.feed()).collect();
        let (calls, asked) = (self.lane.calls(), self.room.asked());
        let can_ask = |host: &Host, job: &Job| {
            !feeds.contains(&job.feed())
                && !self.room.is_closed(&asked, host, job.feed(), job.is_icon())
        };
        // Of equal ones, `max_by_key` gives the last.
        let last = (waiting.iter().enumerate())
            .filter(|(_, (host, job))| {
                !calls.was_silent(host) && host.as_ref().is_some_and(|host| can_ask(host, job))
            })
            .max_by_key(|(_, (_, job))| !calls.failed.contains(&job.feed()));
        let last = last.map(|(at, _)| at);
        if let Some(job) = last.and_then(|last| waiting.remove(last)) {
            waiting.push_front(job);
        }
    }

    /// The first job whose host is free. Leaves out those that cannot be done in this run, and those that another
    /// run did meanwhile. When some wait and none can start, `blocked` says why.
    fn next(
        &mut self,
        waiting: &mut VecDeque<(Option<Host>, Job)>,
        running: usize,
        teller: &mut Teller<'_, impl Fn()>,
    ) -> Result<Option<Next>, StoreError> {
        let Tools { store, places, .. } = &*self.pictures.tools;
        let is_thumbnail = matches!(waiting.front(), Some((_, Job::Thumbnail(_))));
        // New feeds get their icon before that.
        let mut is_over = self.room.asked().is_over || is_thumbnail && self.lane.calls().is_called;
        if !is_over && !self.lane.in_view && places.taken().view_waits == ViewWaits::ForAny {
            // It is woken for each picture meanwhile, so it reads nothing before this.
            self.blocked = Some(Blocked::ByOthers);
            return Ok(None);
        }
        // The user may turn off the pictures at any time.
        is_over |= is_thumbnail && !store.settings()?.list_pictures;
        if is_over {
            waiting.clear();
        }
        if waiting.is_empty() {
            return Ok(None);
        }
        if self.lane.in_view {
            // For all that run too, so that none has to stop in the middle.
            let requests = FOR_ARTICLE * (running + 1);
            if let Some(wait) = store.wait_in_view(requests, self.pictures.tools.now())? {
                self.blocked = Some(Blocked::ByMinute(wait));
                return Ok(None);
            }
        }
        let mut at = 0;
        while let Some((host, job)) = waiting.get(at) {
            // Only looked at here: whoever gives something back wakes this run too, which would never end.
            if self.is_for_others(host.as_ref(), job) {
                self.blocked = Some(Blocked::ByOthers);
                at += 1;
                continue;
            }
            let place = match host {
                None => None,
                Some(host) => match self.room.place(host, job.feed(), job.is_icon()) {
                    Ok(place) => Some(place),
                    Err(closed @ (Closed::Now | Closed::ByOthers)) => {
                        if closed == Closed::ByOthers {
                            self.blocked = Some(Blocked::ByOthers);
                        }
                        at += 1;
                        continue;
                    }
                    Err(Closed::ForRun) => {
                        waiting.remove(at);
                        continue;
                    }
                },
            };
            // Only now, because it asks the database, and most of a long list wait for the same host.
            if let Job::Thumbnail(job) = job
                && !store.is_open(job, self.since(), self.pictures.tools.now())?
            {
                // The background tells of its pictures later, and this list waits for them.
                teller.is_news |= self.lane.in_view;
                waiting.remove(at);
                continue;
            }
            let article = job.article().map(|article| places.article(article));
            if let Some(None) = article {
                // The other run took it just now.
                continue;
            }
            let Some((_, job)) = waiting.remove(at) else {
                break;
            };
            self.tried.insert(job.key());
            return Ok(Some(Next {
                job,
                place,
                article: article.flatten(),
            }));
        }
        Ok(None)
    }

    /// Whether another run has the article, or goes first at the host.
    fn is_for_others(&self, host: Option<&Host>, job: &Job) -> bool {
        let taken = self.pictures.tools.places.taken();
        let is_wanted = match &taken.view_waits {
            ViewWaits::For(hosts) => host.is_some_and(|host| hosts.contains(host)),
            ViewWaits::ForAny => true,
        };
        !self.lane.in_view && is_wanted
            || (job.article()).is_some_and(|article| taken.articles.contains(&article))
    }

    fn end(
        &mut self,
        job: Job,
        found: Found,
        teller: &mut Teller<'_, impl Fn()>,
    ) -> Result<(), StoreError> {
        match found {
            Found::Is(outcome) => {
                self.save(&job, &outcome)?;
                if job.is_icon() {
                    // It is due again only when something reset it, like a feed that names its site now.
                    self.tried.remove(&job.key());
                }
                if matches!(outcome, Outcome::Made { .. }) {
                    teller.is_news = true;
                    self.lane.calls().failed.remove(&job.feed());
                }
            }
            Found::PutOff => {}
            Found::Unreached(unreached) => self.unreached.push((job, unreached)),
        }
        self.settle(false)
    }

    fn save(&self, job: &Job, outcome: &Outcome) -> Result<(), StoreError> {
        let Tools { store, now, .. } = &*self.pictures.tools;
        match job {
            Job::Icon(job) => store.save_icon(job, outcome, now()),
            Job::Thumbnail(job) => store.save_thumbnail(job, outcome, now()),
        }
    }

    /// Counts the failures of hosts that did not answer while others did. At the end of the run, one that
    /// nobody can explain counts when the same host was in doubt before, and somebody answered since then: a
    /// dead site may be all that is due.
    fn settle(&mut self, is_end: bool) -> Result<(), StoreError> {
        let last_answer = self.pictures.tools.pace.last_answer();
        if is_end {
            // Always in this order.
            let mut calls = self.lane.calls();
            let asked = self.room.asked();
            let has_answered =
                |host: &Host| asked.hosts.get(host).is_some_and(|host| host.has_answered);
            let failed = asked.hosts.values().flat_map(|host| &host.failed_for);
            calls.failed.extend(failed);
            // A site may show its page while its icon leads home.
            let is_open = |host: &Host| self.unreached.iter().any(|(_, one)| one.host == *host);
            calls
                .silent
                .retain(|host, _| is_open(host) || !has_answered(host));
            if calls.silent.len() > MOST_SILENT {
                calls.silent.clear();
            }
        }
        for (job, unreached) in std::mem::take(&mut self.unreached) {
            let fault = unreached.fault(last_answer);
            let is_explained = last_answer.is_some_and(|at| at >= unreached.start);
            if !is_explained && !is_end {
                self.unreached.push((job, unreached));
                continue;
            }
            self.was_offline |= is_explained && fault == Fault::Ours;
            let answer = last_answer.filter(|_| fault != Fault::Ours);
            let was_doubted = {
                let mut calls = self.lane.calls();
                let doubt = calls.silent.entry(unreached.host).or_default();
                let before = *doubt;
                *doubt = before.or(answer);
                before.is_some() && before < answer
            };
            if fault == Fault::Host || was_doubted {
                self.save(&job, &Outcome::Failed)?;
            }
        }
        Ok(())
    }
}

impl Tools {
    fn now(&self) -> Timestamp {
        (self.now)()
    }

    fn left_alone(&self) -> MutexGuard<'_, HashMap<Host, LeftAlone>> {
        self.left_alone
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes what an answer says about whether what is in view may ask on. Not needed for a host that wants a pause
    /// itself.
    fn note_answer(&self, asked: &Url, answer: &Url, status: u16, feed: Uuid) {
        let now = self.now();
        let mut hosts = self.left_alone();
        hosts.retain(|_, host| host.is_left(now));
        // Often the same one twice, which changes nothing.
        for url in [asked, answer] {
            let host = Host::of(url);
            match status {
                429 | 500.. if self.pace.is_host_paused(&host, None) => {}
                // Not one that only led there: many feeds may use it.
                429 if same_site(url, answer) => {
                    hosts.entry(host).or_default().for_all = Some(now + LEFT_ALONE);
                }
                429 | 500.. => hosts.entry(host).or_default().fail(feed, now),
                _ => {
                    if let Some(host) = hosts.get_mut(&host) {
                        host.failures.clear();
                    }
                }
            }
        }
    }

    fn is_left_alone(&self, host: &Host, feed: Uuid) -> bool {
        let now = self.now();
        self.left_alone().get(host).is_some_and(|host| {
            LeftAlone::holds(host.for_all, now)
                || LeftAlone::holds(host.for_feeds.get(&feed).copied(), now)
        })
    }
}

/// Until when a host is left alone. As in a run, one feed may name what is broken, and others not. But once closed,
/// it stays so for all of that time, whatever the background hears.
#[derive(Default)]
struct LeftAlone {
    for_all: Option<Timestamp>,
    for_feeds: HashMap<Uuid, Timestamp>,
    /// The feeds for which it failed since it answered.
    failures: HashSet<Uuid>,
}

impl LeftAlone {
    fn holds(until: Option<Timestamp>, now: Timestamp) -> bool {
        !has_come(until, now, LEFT_ALONE)
    }

    fn fail(&mut self, feed: Uuid, now: Timestamp) {
        self.for_feeds.insert(feed, now + LEFT_ALONE);
        self.failures.insert(feed);
        if self.failures.len() >= BROKEN {
            self.for_all = Some(now + LEFT_ALONE);
        }
    }

    /// Whether anything is left to remember. A failure counts for as long as its feed waits.
    fn is_left(&mut self, now: Timestamp) -> bool {
        self.for_feeds
            .retain(|_, until| Self::holds(Some(*until), now));
        self.failures
            .retain(|feed| self.for_feeds.contains_key(feed));
        Self::holds(self.for_all, now) || !self.for_feeds.is_empty()
    }
}

/// Who may be asked in a run.
struct Room {
    tools: Arc<Tools>,
    /// The hosts of feeds whose servers wanted a pause, maybe before the app started.
    paused: HashSet<Host>,
    asked: Mutex<Asked>,
    /// Whether it is that of what is in view, which has its own limits.
    in_view: bool,
}

#[derive(Default)]
struct Asked {
    hosts: HashMap<Host, HostState>,
    /// What has no room left for today.
    full_feeds: HashSet<Uuid>,
    full_hosts: HashSet<Host>,
    is_day_full: bool,
    /// How many pages of articles were asked for.
    pages: usize,
    /// Whether no more may be started.
    is_over: bool,
    error: Option<StoreError>,
}

#[derive(Default)]
struct HostState {
    /// How many requests of this run.
    running: usize,
    /// Whether it did the last time. Until then one request must do, so that a broken server gets no more.
    has_answered: bool,
    /// The feeds for which it is closed since it failed. One of them may name what is broken, and others not.
    failed_for: HashSet<Uuid>,
    /// The feeds for which it failed since it answered. For some of them it may still be asked.
    failures: HashSet<Uuid>,
    /// Whether it said that it gets too many requests.
    is_closed: bool,
}

impl HostState {
    fn is_closed_for(&self, feed: Uuid) -> bool {
        self.is_closed || self.failures.len() >= BROKEN || self.failed_for.contains(&feed)
    }
}

/// What a request says about its host.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    Answer,
    /// This file is broken. The same feed may ask for another one.
    BrokenFile,
    Broken,
}

/// Why a host cannot be asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closed {
    /// This run asks it already, so one of its jobs ends first.
    Now,
    /// Another run does.
    ByOthers,
    ForRun,
}

/// Holds one of the places of a host until it is dropped.
struct Place {
    room: Arc<Room>,
    host: Host,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(host) = self.room.asked().hosts.get_mut(&self.host) {
            host.running -= 1;
        }
        let places = &self.room.tools.places;
        let mut taken = places.taken();
        if let Some(running) = taken.hosts.get_mut(&self.host) {
            *running -= 1;
            if *running == 0 {
                taken.hosts.remove(&self.host);
            }
        }
        drop(taken);
        places.changed.notify_waiters();
    }
}

impl Room {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self) {
        self.asked().is_over = true;
        self.tools.places.changed.notify_waiters();
    }

    /// Ends the run with an error of the database.
    fn fail(&self, error: StoreError) {
        self.asked().error.get_or_insert(error);
        self.stop();
    }

    /// Whether a host cannot be asked for a feed in this run.
    fn is_closed(&self, asked: &Asked, host: &Host, feed: Uuid, is_icon: bool) -> bool {
        asked.is_over
            || asked.full_feeds.contains(&feed)
            || !is_icon && (asked.is_day_full || asked.full_hosts.contains(host))
            || self.paused.contains(host)
            || self.is_held(host, feed)
            || (asked.hosts.get(host)).is_some_and(|host| host.is_closed_for(feed))
    }

    /// Whether a host wants a pause, or is left alone for a while.
    fn is_held(&self, host: &Host, feed: Uuid) -> bool {
        self.tools.pace.is_host_paused(host, None)
            || self.in_view && self.tools.is_left_alone(host, feed)
    }

    fn place(self: &Arc<Self>, host: &Host, feed: Uuid, is_icon: bool) -> Result<Place, Closed> {
        let mut asked = self.asked();
        if self.is_closed(&asked, host, feed, is_icon) {
            return Err(Closed::ForRun);
        }
        let state = asked.hosts.entry(host.clone()).or_default();
        let most = if state.has_answered { FOR_HOST } else { 1 };
        let mut taken = self.tools.places.taken();
        let of_all = taken.hosts.get(host).copied().unwrap_or(0);
        if state.running >= most {
            return Err(Closed::Now);
        }
        if of_all >= FOR_HOST {
            return Err(Closed::ByOthers);
        }
        state.running += 1;
        taken.hosts.insert(host.clone(), of_all + 1);
        Ok(Place {
            room: self.clone(),
            host: host.clone(),
        })
    }

    /// Waits for a place. `None` when there is none in this run.
    async fn wait(self: &Arc<Self>, host: &Host, feed: Uuid, is_icon: bool) -> Option<Place> {
        loop {
            let mut changed = std::pin::pin!(self.tools.places.changed.notified());
            // Before looking, so that no change is missed.
            changed.as_mut().enable();
            match self.place(host, feed, is_icon) {
                Ok(place) => return Some(place),
                Err(Closed::ForRun) => return None,
                Err(Closed::Now | Closed::ByOthers) => changed.await,
            }
        }
    }

    /// Notes how a request for a feed ended.
    fn heard(&self, host: &Host, feed: Uuid, heard: Heard) {
        let mut asked = self.asked();
        let state = asked.hosts.entry(host.clone()).or_default();
        state.has_answered = heard == Heard::Answer;
        if heard == Heard::Answer {
            state.failures.clear();
            return;
        }
        state.failures.insert(feed);
        if heard == Heard::Broken {
            state.failed_for.insert(feed);
        }
    }

    /// Leaves a host alone for this run.
    fn close(&self, host: &Host) {
        let mut asked = self.asked();
        asked.hosts.entry(host.clone()).or_default().is_closed = true;
    }
}

/// Why an address gave nothing.
enum Miss {
    /// Whoever answered has nothing that can be used.
    Nothing,
    /// The server has a problem.
    Failed,
    Unreached(Unreached),
    /// It was not asked, or its picture could not be kept.
    PutOff,
}

/// What went wrong in a job.
#[derive(Default)]
struct Misses {
    has_failed: bool,
    unreached: Option<Unreached>,
    is_put_off: bool,
}

impl Misses {
    fn add(&mut self, miss: Miss) {
        match miss {
            Miss::Nothing => {}
            Miss::Failed => self.has_failed = true,
            Miss::Unreached(unreached) => self.unreached = Some(unreached),
            Miss::PutOff => self.is_put_off = true,
        }
    }

    fn end(self) -> Found {
        match self.unreached {
            _ if self.has_failed => Found::Is(Outcome::Failed),
            Some(unreached) => Found::Unreached(unreached),
            None if self.is_put_off => Found::PutOff,
            None => Found::Is(Outcome::Nothing),
        }
    }
}

type Make = fn(&[u8]) -> Option<Small>;

/// Does one job.
struct Asker {
    room: Arc<Room>,
    feed: Uuid,
    /// `None` for an icon.
    article: Option<Uuid>,
    /// For the first request.
    place: Option<Place>,
    /// The pictures that were asked for.
    tried: Vec<Url>,
    misses: Misses,
}

impl Asker {
    fn is_icon(&self) -> bool {
        self.article.is_none()
    }

    async fn find(mut self, job: &Job) -> Found {
        let made = match job {
            Job::Icon(job) => self.icon(job).await,
            Job::Thumbnail(job) => {
                let pictures = match &job.from {
                    From::Pictures(pictures) => pictures.clone(),
                    From::Page(page) => match self.picture_of_page(job.article, page).await {
                        Ok(picture) => picture.into_iter().collect(),
                        Err(miss) => {
                            self.misses.add(miss);
                            vec![]
                        }
                    },
                };
                self.first(pictures.iter(), kept_thumbnail).await
            }
        };
        made.map_or_else(|| self.misses.end(), Found::Is)
    }

    /// The feed loses an icon that shows nothing, from before such a one was refused. Tells whether it still has
    /// one, which stays whatever its site answers. Also true when the database fails, which ends the run.
    async fn forget_blank(&mut self) -> bool {
        self.try_forget_blank().await.unwrap_or_else(|error| {
            let miss = self.fail(error);
            self.misses.add(miss);
            true
        })
    }

    async fn try_forget_blank(&self) -> Result<bool, StoreError> {
        let store = &self.room.tools.store;
        let Some(old) = blocking(|| store.icon_file(self.feed))? else {
            return Ok(false);
        };
        let path = self.room.tools.path(old);
        // Without the file nothing can be said. `clean` finds out why it is away.
        let is_blank =
            off_thread(move || fs::read(path).is_ok_and(|bytes| small::is_blank(&bytes)));
        let is_blank = is_blank.await.unwrap_or(false);
        if is_blank {
            blocking(|| store.forget_icon(self.feed, old))?;
        }
        Ok(!is_blank)
    }

    async fn icon(&mut self, job: &IconJob) -> Option<Outcome> {
        let offered = job.offered.iter();
        if job.offered_first
            && let Some(made) = self.first(offered.clone(), small::icon).await
        {
            return Some(made);
        }
        if !job.no_pages {
            let page = self.head(&job.site).await;
            // It may be a login page, or the site is for sale. But many feeds name an old address of their site, so
            // it is good enough for a first icon.
            let is_elsewhere = |page: &Response| !same_site(&page.final_url, &job.site);
            if page.as_ref().is_ok_and(is_elsewhere) && self.forget_blank().await {
                return None;
            }
            let links = match page {
                Ok(page) => off_thread(move || icon_links(&page.body, &page.final_url)).await,
                Err(Miss::Nothing) => Some(icon_links("", &job.site)),
                Err(miss) => {
                    self.misses.add(miss);
                    None
                }
            };
            let links = links.unwrap_or_default();
            let most = FOR_ICON - 1 - offered.len();
            let links = links.iter().take(most);
            if let Some(made) = self.first(links, small::icon).await {
                return Some(made);
            }
        }
        let made = self.first(offered, square_icon).await;
        if made.is_none() {
            self.forget_blank().await;
        }
        made
    }

    /// The picture that a page names in its head. An error when nobody may use it.
    async fn picture_of_page(&mut self, article: Uuid, page: &Url) -> Result<Option<Url>, Miss> {
        let page = self.head(page).await?;
        let store = &self.room.tools.store;
        let is_own = blocking(|| store.is_own_page(article, &page.final_url));
        let is_own = is_own.map_err(|error| self.fail(error))?;
        if !is_own || !page.is_html() {
            return Err(Miss::Nothing);
        }
        let found = off_thread(move || picture_in_head(&page.body, &page.final_url));
        Ok(found.await.flatten())
    }

    /// The small copy of the first of these that can be used.
    async fn first(&mut self, pictures: impl Iterator<Item = &Url>, make: Make) -> Option<Outcome> {
        for address in pictures {
            if self.tried.contains(address) {
                continue;
            }
            self.tried.push(address.clone());
            match self.picture(address, make).await {
                Ok(file) => {
                    let address = address.clone();
                    return Some(Outcome::Made { address, file });
                }
                Err(miss) => self.misses.add(miss),
            }
        }
        None
    }

    async fn picture(&mut self, address: &Url, make: Make) -> Result<FileKey, Miss> {
        let fetcher = self.room.tools.fetcher.clone();
        let answer = self.ask(address, false, MAX_PICTURE, |request| async move {
            fetcher.get_bytes(request).await
        });
        let bytes = answer.await?.body;
        let tools = self.room.tools.clone();
        let made = off_thread(move || {
            let Some(small) = make(&bytes) else {
                return Ok(None);
            };
            // Also when it is there: `clean` may be about to delete an old file.
            write(&tools.path(small.file), &small.bytes)?;
            Ok::<_, io::Error>(Some(small.file))
        });
        // A decoder that panics met a broken picture.
        match made.await.unwrap_or(Ok(None)) {
            Ok(file) => file.ok_or(Miss::Nothing),
            Err(_) => {
                self.room.stop();
                Err(Miss::PutOff)
            }
        }
    }

    async fn head(&mut self, page: &Url) -> Result<Response, Miss> {
        let fetcher = self.room.tools.fetcher.clone();
        let answer = self.ask(page, true, MAX_HEAD, |request| async move {
            fetcher.get_head(request).await
        });
        answer.await
    }

    /// Asks once all limits allow it, and writes down what it cost.
    async fn ask<B, F: Future<Output = Result<Response<B>, FetchError>>>(
        &mut self,
        url: &Url,
        is_page: bool,
        max_bytes: usize,
        get: impl FnOnce(Request) -> F,
    ) -> Result<Response<B>, Miss> {
        let host = Host::of(url);
        let place = match self.place.take().filter(|place| place.host == host) {
            Some(place) => place,
            None => {
                let place = self.room.wait(&host, self.feed, self.is_icon()).await;
                place.ok_or(Miss::PutOff)?
            }
        };
        let Tools { store, pace, .. } = &*self.room.tools;
        let _turn = match is_page {
            true => Some(pace.turn_in_background(url).await),
            false => None,
        };
        // It may have said so while this waited.
        if self.room.is_held(&host, self.feed) {
            return Err(Miss::PutOff);
        }
        let counted = blocking(|| self.start(url, max_bytes as u64));
        let counted = counted.map_err(|error| self.fail(error))?;
        let Some(counted) = counted else {
            return Err(Miss::PutOff);
        };
        self.room.asked().pages += usize::from(is_page && !self.is_icon());
        let read = Arc::new(AtomicU64::new(0));
        let request = Request {
            url: url.clone(),
            max_bytes,
            etag: None,
            last_modified: None,
            read: Some(read.clone()),
        };
        let (began, start, known) = (Instant::now(), Timestamp::now(), pace.last_answer());
        let answer = get(request).await;
        let answered = answer.as_ref().ok();
        let answered = answered.and_then(|answer| answer.final_url.host_str());
        blocking(|| store.end_request(counted, answered, read.load(Ordering::Relaxed)))
            .map_err(|error| self.fail(error))?;
        // Only a redirect may lead home, and says nothing about the host. An icon has a few more candidates, maybe
        // there.
        let leads_home = self.is_icon() && matches!(answer, Err(FetchError::BlockedAddress));
        let (answer, heard) = match answer {
            Ok(answer) => {
                pace.heard(url, &answer, began);
                pace.heard_from_outside();
                // The site may only have lost this one. When it has too much to do, it says 503.
                let is_file = answer.status == 500 && self.is_icon() && !is_page;
                if !is_file {
                    let tools = &self.room.tools;
                    tools.note_answer(url, &answer.final_url, answer.status, self.feed);
                }
                match answer.status {
                    200..=299 => (Ok(answer), Heard::Answer),
                    429 => {
                        // In view a host that only led to this one is closed just for the feed.
                        if !self.room.in_view || same_site(url, &answer.final_url) {
                            self.room.close(&host);
                        }
                        (Err(Miss::Failed), Heard::Broken)
                    }
                    _ if is_file => (Err(Miss::Failed), Heard::BrokenFile),
                    500.. => (Err(Miss::Failed), Heard::Broken),
                    _ => (Err(Miss::Nothing), Heard::Answer),
                }
            }
            Err(error) if is_silence(error, url) => {
                let unreached = Unreached {
                    host: host.clone(),
                    start,
                    end: Timestamp::now(),
                    known,
                };
                (Err(Miss::Unreached(unreached)), Heard::Broken)
            }
            Err(_) => (Err(Miss::Nothing), Heard::Answer),
        };
        if !leads_home {
            self.room.heard(&host, self.feed, heard);
        }
        drop(place);
        answer
    }

    /// Writes the request down, or notes what is full. Since the job began, the user may have turned off the
    /// pictures, left the feed or saved the article.
    fn start(&self, url: &Url, most: u64) -> Result<Option<i64>, StoreError> {
        let (store, now) = (&self.room.tools.store, self.room.tools.now());
        if let Some(article) = self.article
            && (!store.settings()?.list_pictures
                || self.room.in_view && store.is_for_background(article)?)
        {
            return Ok(None);
        }
        if !store.follows(self.feed)? {
            return Ok(None);
        }
        let purpose = match url.host_str() {
            Some(host) if self.room.in_view => Purpose::InView(host),
            Some(host) if !self.is_icon() => Purpose::Background(host),
            _ => Purpose::Icon,
        };
        let request = store.start_request(self.feed, purpose, most, now)?;
        if request.is_none() {
            let full = store.what_is_full(self.feed, purpose, most, now)?;
            let mut asked = self.room.asked();
            match full {
                Some(Full::Feed) => {
                    asked.full_feeds.insert(self.feed);
                }
                Some(Full::Host) => {
                    asked.full_hosts.insert(Host::of(url));
                }
                Some(Full::Day) => asked.is_day_full = true,
                // `next` keeps room for whoever runs, so this is only for a job that asks more than it should.
                Some(Full::Minute) | None => {}
            }
        }
        Ok(request)
    }

    fn fail(&self, error: StoreError) -> Miss {
        self.room.fail(error);
        Miss::PutOff
    }
}

/// Reads outside content on another thread. `None` when that panics.
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    spawn_blocking(work).await.ok()
}

/// Whether nobody was there. A name that leads home may be the login page of a network, before a guest is let
/// out.
fn is_silence(error: FetchError, url: &Url) -> bool {
    match error {
        FetchError::Network | FetchError::Timeout => true,
        FetchError::BlockedAddress => url.domain().is_some(),
        _ => false,
    }
}

/// The names of the files in a folder, without empty ones, which are left after a power cut. None when there is
/// no folder. An error when it is a link that leads nowhere, because its disk may only be away.
fn names(folder: &Path) -> io::Result<HashSet<String>> {
    let files = match fs::read_dir(folder) {
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(folder).is_err() =>
        {
            return Ok(HashSet::new());
        }
        files => files?,
    };
    let mut names = HashSet::new();
    for file in files {
        let file = file?;
        let is_empty = file.metadata().is_ok_and(|data| data.len() == 0);
        names.extend(file.file_name().into_string().ok().filter(|_| !is_empty));
    }
    Ok(names)
}

fn kept_thumbnail(bytes: &[u8]) -> Option<Small> {
    small::thumbnail(bytes).filter(|small| small.bytes.len() <= MAX_THUMBNAIL)
}

/// What a feed names is often a wide logo with letters, which nobody can read when it is small.
fn square_icon(bytes: &[u8]) -> Option<Small> {
    let (_, (width, height)) = inspect(bytes)?;
    let (longer, shorter) = (u64::from(width.max(height)), u64::from(width.min(height)));
    // The sides differ by at most a quarter.
    (longer * 3 <= shorter * 4).then(|| small::icon(bytes))?
}

#[cfg(test)]
mod tests;
