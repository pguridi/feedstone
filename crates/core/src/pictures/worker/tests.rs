//! Every name leads to a server of these tests, which knows the sites by their names.

use std::io::Cursor;
use std::pin::pin;
use std::task::{Context, Waker};

use image::{Rgb, RgbImage, Rgba, RgbaImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::extract::metadata::{Metadata, Origin, Sourced};
use crate::settings::Settings;
use crate::sources::FeedSource;
use crate::store::{FetchState, NewItem, Saved};
use crate::test_folder::TestFolder;

const MB: u64 = 1_000_000;
const DAY: SignedDuration = SignedDuration::from_hours(24);

fn url(address: &str) -> Url {
    Url::parse(address).unwrap()
}

fn hash_of(bytes: &[u8]) -> FileKey {
    Sha256::digest(bytes).into()
}

// Pictures

/// Another one for each number.
fn drawing(width: u32, height: u32, number: u32) -> Vec<u8> {
    let [_, red, green, blue] = (number * 7 + 1).to_be_bytes();
    filled(width, height, [red, green, blue])
}

fn filled(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let [red, green, blue] = color;
    png(&RgbaImage::from_pixel(
        width,
        height,
        Rgba([red, green, blue, 255]),
    ))
}

fn png(picture: &RgbaImage) -> Vec<u8> {
    let mut bytes = vec![];
    let to = &mut Cursor::new(&mut bytes);
    picture.write_to(to, image::ImageFormat::Png).unwrap();
    bytes
}

fn photo(number: u32) -> Reply {
    Reply::body(drawing(120, 100, number))
}

fn logo(number: u32) -> Reply {
    Reply::body(drawing(64, 64, number))
}

fn icon_file(number: u32) -> FileKey {
    small::icon(&drawing(64, 64, number)).unwrap().file
}

// The server

#[derive(Clone)]
struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
    how: How,
    /// Whether it comes only after `Web::release`.
    is_held: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Whole,
    /// Closes the connection without a word.
    HangUp,
    /// Says that there are so many bytes, and is silent after those that there are.
    Announce(u64),
    /// Says so, and closes the connection after those that there are.
    BreakOff(u64),
    /// A byte, and a second later the next.
    Drip,
    /// Sends the body again and again.
    Endless,
}

impl Reply {
    fn body(body: impl Into<Vec<u8>>) -> Reply {
        Reply {
            status: 200,
            headers: String::new(),
            body: body.into(),
            how: How::Whole,
            is_held: false,
        }
    }

    fn status(status: u16) -> Reply {
        Reply {
            status,
            ..Reply::body("")
        }
    }

    fn header(mut self, name: &str, value: &str) -> Reply {
        self.headers += &format!("{name}: {value}\r\n");
        self
    }

    fn how(self, how: How) -> Reply {
        Reply { how, ..self }
    }

    fn held(self) -> Reply {
        let is_held = true;
        Reply { is_held, ..self }
    }

    fn page(head: &str) -> Reply {
        Reply::body(format!(
            "<html><head>{head}</head><body>Hello</body></html>"
        ))
        .header("content-type", "text/html")
    }

    fn to(address: &str) -> Reply {
        Reply::status(302).header("location", address)
    }
}

/// All sites there are. What it does not know is not found.
#[derive(Default)]
struct Web {
    state: Mutex<Served>,
    changed: Notify,
}

#[derive(Default)]
struct Served {
    /// By host and path.
    replies: HashMap<String, Reply>,
    is_offline: bool,
    /// Whether replies that are held may go.
    is_released: bool,
    /// How many requests came while it was offline.
    lost: usize,
    /// How long each answer takes.
    delay: Duration,
    /// The addresses that were asked, in this order, without those that nobody could reach.
    asked: Vec<String>,
    /// What was sent, in lower case.
    requests: Vec<String>,
    running: HashMap<String, usize>,
    most_for_host: usize,
    most: usize,
    /// Answers wait until so many have run at a time, but not for ever.
    wait_for: usize,
}

impl Served {
    fn count(&self, start: &str) -> usize {
        let asked = self.asked.iter();
        asked.filter(|address| address.starts_with(start)).count()
    }
}

impl Web {
    fn state(&self) -> MutexGuard<'_, Served> {
        self.state.lock().unwrap()
    }

    fn put(&self, address: &str, reply: Reply) {
        self.state().replies.insert(address.into(), reply);
    }

    /// What was asked since the last time.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.state().asked)
    }

    fn count(&self, start: &str) -> usize {
        self.state().count(start)
    }

    fn release(&self) {
        self.state().is_released = true;
        self.changed.notify_waiters();
    }

    async fn until(&self, is_so: impl Fn(&Served) -> bool) {
        loop {
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            if is_so(&self.state()) {
                return;
            }
            changed.await;
        }
    }

    /// Until addresses with this start were asked for so often.
    async fn until_asked(&self, start: &str, count: usize) {
        let is_enough = self.until(|state| state.count(start) >= count);
        let in_time = tokio::time::timeout(Duration::from_secs(20), is_enough).await;
        assert!(in_time.is_ok(), "{start} was not asked");
    }

    async fn serve(self: Arc<Self>, listener: TcpListener) {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(self.clone().answer(stream));
        }
    }

    async fn answer(self: Arc<Self>, mut stream: TcpStream) -> Option<()> {
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.ok()?);
        }
        let request = String::from_utf8(request).unwrap();
        let path = request.split(' ').nth(1)?.to_owned();
        let request = request.to_ascii_lowercase();
        let host = request.split("host: ").nth(1)?.lines().next()?.to_owned();
        let address = format!("{host}{path}");
        let (reply, waits) = {
            let mut state = self.state();
            if state.is_offline {
                state.lost += 1;
                return None;
            }
            state.asked.push(address.clone());
            state.requests.push(request);
            let running = state.running.entry(host.clone()).or_default();
            *running += 1;
            let (running, all) = (*running, state.running.values().sum());
            state.most_for_host = state.most_for_host.max(running);
            state.most = state.most.max(all);
            let is_first = state.asked.len() == 1;
            let reply = state.replies.get(&address).cloned();
            (reply.unwrap_or(Reply::status(404)), !is_first)
        };
        self.changed.notify_waiters();
        if waits {
            let enough = self.until(|state| state.most >= state.wait_for);
            let _ = tokio::time::timeout(Duration::from_secs(10), enough).await;
        }
        if reply.is_held {
            self.until(|state| state.is_released).await;
        }
        let delay = self.state().delay;
        tokio::time::sleep(delay).await;
        *self.state().running.get_mut(&host).unwrap() -= 1;
        send(&mut stream, reply).await.ok()
    }
}

async fn send(stream: &mut TcpStream, reply: Reply) -> io::Result<()> {
    let length = match reply.how {
        How::HangUp => return Ok(()),
        How::Announce(length) | How::BreakOff(length) => format!("content-length: {length}"),
        How::Whole | How::Drip => format!("content-length: {}", reply.body.len()),
        // The end is where the connection ends.
        How::Endless => "x-end: none".into(),
    };
    let start = format!(
        "HTTP/1.1 {} X\r\n{}{length}\r\nconnection: close\r\n\r\n",
        reply.status, reply.headers
    );
    stream.write_all(start.as_bytes()).await?;
    match reply.how {
        How::Drip => {
            for byte in &reply.body {
                stream.write_all(&[*byte]).await?;
                stream.flush().await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
        How::Endless => loop {
            stream.write_all(&reply.body).await?;
        },
        _ => stream.write_all(&reply.body).await?,
    }
    stream.flush().await?;
    if matches!(reply.how, How::Announce(_)) {
        // Until the other side has had enough.
        let _ = stream.read_u8().await;
    }
    Ok(())
}

// The app

struct App {
    pictures: Pictures,
    store: Arc<Store>,
    pace: Arc<Pace>,
    web: Arc<Web>,
    /// How far the clock of the store is ahead.
    ahead: Arc<Mutex<SignedDuration>>,
    folder: TestFolder,
}

impl App {
    async fn new() -> App {
        App::patient(Duration::from_secs(30)).await
    }

    /// With this time limit for a request.
    async fn patient(timeout: Duration) -> App {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();
        let web = Arc::new(Web::default());
        tokio::spawn(web.clone().serve(listener));
        let fetcher = Arc::new(Fetcher::leading_to(server, timeout));
        App::start(TestFolder::new(), web, fetcher, Arc::default())
    }

    fn start(
        folder: TestFolder,
        web: Arc<Web>,
        fetcher: Arc<Fetcher>,
        ahead: Arc<Mutex<SignedDuration>>,
    ) -> App {
        let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
        let pace = Arc::new(Pace::new());
        let clock = ahead.clone();
        let tools = Tools {
            folder: folder.join("pictures"),
            store: store.clone(),
            fetcher,
            pace: pace.clone(),
            now: Box::new(move || Timestamp::now() + *clock.lock().unwrap()),
            places: Arc::default(),
            left_alone: Mutex::default(),
        };
        let pictures = Pictures {
            tools: Arc::new(tools),
            background: Lane::new(false, Duration::ZERO),
            in_view: Lane::new(true, Duration::ZERO),
            view: Mutex::default(),
        };
        App {
            pictures,
            store,
            pace,
            web,
            ahead,
            folder,
        }
    }

    /// The same data after the app was started again.
    fn restarted(self) -> App {
        let fetcher = self.pictures.tools.fetcher.clone();
        App::start(self.folder, self.web, fetcher, self.ahead)
    }

    fn now(&self) -> Timestamp {
        self.pictures.tools.now()
    }

    fn wait(&self, time: SignedDuration) {
        *self.ahead.lock().unwrap() += time;
    }

    async fn work(&self) {
        let work = self.pictures.work(|| ());
        let done = tokio::time::timeout(Duration::from_secs(120), work).await;
        assert!(done.expect("it ends").is_ok());
    }

    /// Until so many feeds have one.
    async fn until_icons(&self, count: usize) {
        let start = Instant::now();
        let icons = || {
            let infos = self.store.feed_infos().unwrap();
            infos.iter().filter(|info| info.icon.is_some()).count()
        };
        while icons() != count {
            assert!(start.elapsed() < Duration::from_secs(20), "{count} icons");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Follows `http://<host>/feed`.
    fn follow(&self, host: &str) -> Uuid {
        let site = url(&format!("http://{host}/"));
        let feed = url(&format!("http://{host}/feed"));
        self.store.add_feed(&feed, host, Some(&site)).unwrap()
    }

    /// Follows a feed whose icon is there, for tests of thumbnails.
    async fn follow_with_icon(&self, host: &str) -> Uuid {
        let feed = self.follow(host);
        self.web
            .put(&format!("{host}/apple-touch-icon.png"), logo(1));
        self.work().await;
        assert!(self.icon(feed).is_some());
        self.web.asked();
        feed
    }

    /// The home page of `news.example` names two icons, of which the first gives this.
    fn serve_two_icons(&self, first: Reply) {
        let links =
            "<link rel=icon href=/a.png sizes=64x64><link rel=icon href=/b.png sizes=32x32>";
        self.web.put("news.example/", Reply::page(links));
        self.web.put("news.example/a.png", first);
        self.web.put("news.example/b.png", logo(1));
    }

    /// The feed names this picture as its own.
    fn offer(&self, feed: Uuid, picture: &str) {
        let picture = url(&format!("http://{picture}"));
        self.store
            .set_offered_picture(feed, Some(&picture))
            .unwrap();
    }

    /// The feed has this file as its icon, as an older version stored it.
    fn had_icon(&self, feed: Uuid, bytes: &[u8]) {
        let file = hash_of(bytes);
        fs::create_dir_all(&self.pictures.tools.folder).unwrap();
        write(&self.pictures.tools.path(file), bytes).unwrap();
        let jobs = self.store.icon_jobs(self.now()).unwrap();
        let job = jobs.iter().find(|job| job.feed == feed).unwrap();
        let address = url("http://old.example/icon.png");
        let made = Outcome::Made { address, file };
        self.store.save_icon(job, &made, self.now()).unwrap();
    }

    /// An entry on the site of the feed. Later ones are newer.
    fn article(&self, feed: Uuid, link: &str, picture: Option<&str>) -> Uuid {
        let item = NewItem {
            feed_id: feed,
            item_key: link.into(),
            link: Some(url(link)),
            metadata: Metadata {
                title: Some(Sourced {
                    value: format!("Story at {link}"),
                    origin: Origin::Feed,
                }),
                image: picture.map(|picture| Sourced {
                    value: url(picture),
                    origin: Origin::Feed,
                }),
                ..Metadata::default()
            },
            tags: vec![],
            blocks: vec![],
            text: format!("Words of {link}."),
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: None,
            origin: Some(url(link).join("/").unwrap()),
        };
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("left out"),
        }
    }

    /// An article with a picture at this address, which gives this.
    fn pictured(&self, feed: Uuid, link: &str, picture: &str, reply: Reply) -> Uuid {
        self.web.put(picture, reply);
        let picture = format!("http://{picture}");
        self.article(feed, &format!("http://{link}"), Some(&picture))
    }

    /// So many articles, the oldest first, each with a picture on this host.
    fn many(&self, feed: Uuid, host: &str, count: u32) -> Vec<Uuid> {
        let one = |n| {
            let (link, picture) = (format!("{host}/{n}"), format!("{host}/{n}.png"));
            self.pictured(feed, &link, &picture, photo(n))
        };
        (0..count).map(one).collect()
    }

    /// Brings 20 newer articles, so that those before are no longer among the newest of the feed.
    fn bury(&self, feed: Uuid, host: &str) {
        for n in 0..20 {
            self.article(feed, &format!("http://{host}/newer/{n}"), None);
        }
    }

    /// The server of this feed wants an hour without requests.
    fn pause(&self, feed: Uuid) {
        let state = FetchState {
            paused_until: Some(Timestamp::now() + SignedDuration::from_hours(1)),
            ..FetchState::default()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    /// Follows so many sites that never answer.
    fn follow_dead(&self, name: &str, count: usize) {
        for n in 0..count {
            let host = format!("{name}{n}.example");
            self.follow(&host);
            let reply = Reply::body("").how(How::HangUp);
            self.web.put(&format!("{host}/"), reply);
        }
    }

    /// So many articles of a feed, each with a picture at a server that never answers.
    fn name_silent(&self, feed: Uuid, name: &str, count: usize) {
        for n in 0..count {
            let host = format!("{name}{n}.example");
            let reply = Reply::body("").how(How::HangUp);
            self.pictured(feed, &format!("{host}/1"), &format!("{host}/a.png"), reply);
        }
    }

    /// Follows so many feeds whose icons are there.
    async fn follow_all(&self, name: &str, count: usize) -> Vec<Uuid> {
        let mut feeds = vec![];
        for n in 0..count {
            feeds.push(self.follow_with_icon(&format!("{name}{n}.example")).await);
        }
        feeds
    }

    /// Does one job, for the icon of a feed.
    fn asker(&self, room: &Arc<Room>, feed: Uuid) -> Asker {
        Asker {
            room: room.clone(),
            feed,
            article: None,
            place: None,
            tried: vec![],
            misses: Misses::default(),
        }
    }

    fn icon(&self, feed: Uuid) -> Option<FileKey> {
        let infos = self.store.feed_infos().unwrap();
        infos.iter().find(|info| info.feed.id == feed)?.icon
    }

    fn thumbnail(&self, article: Uuid) -> Option<FileKey> {
        let cards = self.store.latest(1_000).unwrap();
        cards.iter().find(|card| card.id == article)?.thumbnail
    }

    /// Whether the icon of a feed is to be looked for at this time from now.
    fn is_due(&self, feed: Uuid, later: SignedDuration) -> bool {
        let jobs = self.store.icon_jobs(self.now() + later).unwrap();
        jobs.iter().any(|job| job.feed == feed)
    }

    /// Checks how much a feed loaded today, by what still has room.
    fn assert_loaded(&self, feed: Uuid, bytes: u64) {
        let has_room = |most| {
            self.store
                .what_is_full(feed, Purpose::Icon, most, self.now())
                .unwrap()
                .is_none()
        };
        assert!(has_room(20 * MB - bytes), "more than {bytes}");
        assert!(!has_room(20 * MB - bytes + 1), "less than {bytes}");
    }

    fn files(&self) -> Vec<String> {
        let Ok(files) = fs::read_dir(&self.pictures.tools.folder) else {
            return vec![];
        };
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.collect()
    }
}

/// Calls while another one runs, and tells whether it ended at once.
fn call(pictures: &Pictures) -> bool {
    let mut seen = Context::from_waker(Waker::noop());
    pin!(pictures.work(|| ())).poll(&mut seen).is_ready()
}

// Icons

#[tokio::test]
async fn one_look_at_a_feed_asks_its_home_page_and_one_icon() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.web.put(
        "news.example/",
        Reply::page("<link rel=apple-touch-icon href=/touch.png>"),
    );
    app.web.put("news.example/touch.png", logo(1));
    app.work().await;
    let expected = ["news.example/", "news.example/touch.png"];
    assert_eq!(app.web.asked(), expected);
    let file = app.icon(feed).unwrap();
    assert_eq!(file, icon_file(1));
    let icon = app.pictures.read(file).unwrap();
    assert_eq!((icon.mime, hash_of(&icon.bytes)), ("image/png", file));
    // Nothing is due.
    app.work().await;
    assert!(app.web.asked().is_empty());
}

#[tokio::test]
async fn a_site_that_shows_no_page_still_gives_the_icon_at_the_usual_address() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.web.put("news.example/", Reply::status(403));
    app.web.put("news.example/favicon.ico", logo(1));
    app.work().await;
    let expected = [
        "news.example/",
        "news.example/apple-touch-icon.png",
        "news.example/favicon.ico",
    ];
    assert_eq!(app.web.asked(), expected);
    assert!(app.icon(feed).is_some());
}

#[tokio::test]
async fn for_an_icon_at_most_five_are_asked() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.offer(feed, "cdn.example/feed.png");
    app.web.put("cdn.example/feed.png", logo(2));
    let head = "<link rel=icon href=/a.png><link rel=icon href=/b.png>";
    app.web.put("news.example/", Reply::page(head));
    app.work().await;
    let asked = app.web.asked();
    assert_eq!(asked.len(), 5, "{asked:?}");
    assert_eq!(asked[4], "cdn.example/feed.png");
    assert_eq!(app.icon(feed), Some(icon_file(2)));
}

#[tokio::test]
async fn a_wide_picture_of_a_feed_is_no_icon() {
    for (width, is_icon) in [(80, true), (81, false)] {
        let app = App::new().await;
        let feed = app.follow("news.example");
        app.offer(feed, "news.example/feed.png");
        let picture = Reply::body(drawing(width, 60, 1));
        app.web.put("news.example/feed.png", picture);
        app.work().await;
        assert_eq!(app.icon(feed).is_some(), is_icon, "{width}");
    }
}

/// Substack allows its feeds, and not its pages.
#[tokio::test]
async fn a_service_is_asked_only_for_the_picture_that_the_feed_names() {
    let app = App::new().await;
    let feed = app.follow("ana.substack.com");
    let other = app.follow("bob.substack.com");
    app.offer(feed, "cdn.example/ana.png");
    app.web.put("cdn.example/ana.png", logo(1));
    app.work().await;
    assert_eq!(app.web.asked(), ["cdn.example/ana.png"]);
    assert!(app.icon(feed).is_some());
    assert!(app.icon(other).is_none());
    assert!(!app.is_due(other, SignedDuration::ZERO), "it has none");
}

#[tokio::test]
async fn an_icon_that_fails_keeps_the_old_one() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let old = app.icon(feed);
    for status in [404, 500] {
        app.web.put("news.example/", Reply::status(status));
        app.web
            .put("news.example/apple-touch-icon.png", Reply::status(status));
        app.wait(DAY * 30);
        app.work().await;
        assert!(!app.web.asked().is_empty(), "it is renewed");
        assert_eq!(app.icon(feed), old);
    }
}

#[tokio::test]
async fn an_icon_that_fails_waits_1_and_7_and_then_30_days() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let minute = SignedDuration::from_mins(1);
    for days in [1, 7, 30, 30] {
        app.work().await;
        assert!(!app.web.asked().is_empty());
        app.work().await;
        assert!(app.web.asked().is_empty());
        assert!(!app.is_due(feed, DAY * days - minute), "{days}");
        assert!(app.is_due(feed, DAY * days), "{days}");
        app.wait(DAY * days);
    }
}

/// Some are from before the update, and some imported. Nobody opens them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_followed_feed_gets_an_icon_without_being_opened() {
    let app = App::new().await;
    let feeds: Vec<_> = (0..300)
        .map(|n| {
            let host = format!("site{n}.example");
            app.web.put(&format!("{host}/favicon.ico"), logo(n));
            app.follow(&host)
        })
        .collect();
    app.work().await;
    for (feed, n) in feeds.iter().zip(0..) {
        assert_eq!(app.icon(*feed), Some(icon_file(n)), "{n}");
    }
    assert_eq!(app.web.asked().len(), 900);
}

#[tokio::test]
async fn feeds_that_come_while_it_runs_get_their_icon_in_the_same_run() {
    let app = App::new().await;
    app.follow("first.example");
    app.web.put("first.example/favicon.ico", logo(1));
    app.web.put("late.example/favicon.ico", logo(2));
    let late = Mutex::new(None);
    // The first one has just arrived. The app calls whenever there is a new feed.
    let work = app.pictures.work(|| {
        late.lock().unwrap().get_or_insert_with(|| {
            call(&app.pictures);
            app.follow("late.example")
        });
    });
    assert!(work.await.is_ok());
    let late = late.lock().unwrap().unwrap();
    assert!(app.icon(late).is_some());
}

/// As in an import: its icon came by its host, and then the feed is read and names its site, for which the
/// database forgets the icon.
#[tokio::test]
async fn an_icon_that_is_forgotten_while_it_runs_comes_back_in_the_same_run() {
    let app = App::new().await;
    let link = url("http://new.example/feed");
    let feed = app.store.add_feed(&link, "", None).unwrap();
    app.web.put("new.example/favicon.ico", logo(1));
    // It keeps the run busy.
    app.follow("slow.example");
    app.web.put("slow.example/", Reply::body("").held());
    let is_read = Mutex::new(false);
    let work = app.pictures.work(|| {
        if !std::mem::replace(&mut *is_read.lock().unwrap(), true) {
            assert!(app.icon(feed).is_some());
            let site = url("http://new.example/");
            app.store.fill_feed(feed, "New", Some(&site)).unwrap();
            assert!(app.icon(feed).is_none());
            call(&app.pictures);
            app.web.release();
        }
    });
    assert!(work.await.is_ok());
    assert!(app.icon(feed).is_some());
}

// Thumbnails

#[tokio::test]
async fn a_new_article_gets_its_picture() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let named = "http://news.example/1.png";
    let article = app.article(feed, "http://news.example/1", Some(named));
    app.web.put("news.example/1.png", photo(1));
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/1.png"]);
    let picture = app.pictures.read(app.thumbnail(article).unwrap()).unwrap();
    assert_eq!(picture.mime, "image/jpeg");
    app.work().await;
    assert!(app.web.asked().is_empty());
}

#[tokio::test]
async fn a_picture_that_does_not_pass_leads_to_the_next() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let article = app.article(feed, "http://news.example/1", None);
    let page = Reply::page("<meta property=og:image content=//cdn.example/1.png>");
    app.web.put("news.example/1", page);
    app.web.put("cdn.example/1.png", photo(1));
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/1", "cdn.example/1.png"]);
    assert!(app.thumbnail(article).is_some());

    // One of 90 pixels is a preview.
    let small = Reply::body(drawing(90, 90, 1));
    app.web.put("news.example/2.png", small);
    let article = app.article(
        feed,
        "http://news.example/2",
        Some("http://news.example/2.png"),
    );
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/2.png"]);
    assert!(app.thumbnail(article).is_none());
}

/// The list has only a few pages of a feed at a time.
#[tokio::test]
async fn one_run_reads_the_pages_of_all_new_articles() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let articles: Vec<_> = (0..12)
        .map(|n| {
            let head = format!("<meta property=og:image content=/{n}.png>");
            app.web
                .put(&format!("news.example/{n}"), Reply::page(&head));
            app.web.put(&format!("news.example/{n}.png"), photo(n));
            app.article(feed, &format!("http://news.example/{n}"), None)
        })
        .collect();
    app.work().await;
    let without = articles.iter().filter(|one| app.thumbnail(**one).is_none());
    assert_eq!(without.count(), 0);
}

#[tokio::test]
async fn icons_come_first_and_then_the_newest_pictures() {
    let app = App::new().await;
    let feeds = [app.follow("a.example"), app.follow("b.example")];
    let mut expected = vec![];
    for n in 0..6 {
        // One host, one after the other: they are too few for two at a time to change the order.
        let picture = format!("http://cdn.example/{n}.png");
        app.article(
            feeds[n % 2],
            &format!("http://a.example/{n}"),
            Some(&picture),
        );
        expected.insert(0, format!("cdn.example/{n}.png"));
        app.web
            .put(&format!("cdn.example/{n}.png"), photo(n as u32));
    }
    app.work().await;
    let asked = app.web.asked();
    let (icons, pictures) = asked.split_at(6);
    assert!(icons.iter().all(|one| !one.starts_with("cdn")), "{asked:?}");
    // Two at a time may arrive in any order.
    let place = |one: &String| pictures.iter().position(|other| other == one).unwrap();
    for (n, one) in expected.iter().enumerate() {
        assert!(place(one).abs_diff(n) <= 1, "{asked:?}");
    }
}

#[tokio::test]
async fn the_same_file_is_stored_once() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let before = app.files().len();
    let articles = [1, 2].map(|n| {
        let picture = format!("news.example/{n}.png");
        app.pictured(feed, &format!("news.example/{n}"), &picture, photo(5))
    });
    app.work().await;
    let [one, other] = articles.map(|article| app.thumbnail(article));
    assert!(one.is_some() && one == other);
    assert_eq!(app.files().len(), before + 1);
}

#[tokio::test]
async fn turning_the_setting_off_stops_it_after_the_current_picture() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.many(feed, "news.example", 10);
    let off = Settings {
        list_pictures: false,
        ..Settings::default()
    };
    let work = app.pictures.work(|| {
        app.store.save_settings(&off).unwrap();
    });
    assert!(work.await.is_ok());
    let count = app.web.asked().len();
    assert!((1..=3).contains(&count), "{count}");
    // Icons stay.
    let other = app.follow_with_icon("other.example").await;
    assert!(app.icon(other).is_some());
    app.store.save_settings(&Settings::default()).unwrap();
    app.work().await;
    assert_eq!(app.web.asked().len(), 10 - count, "the others were left");
}

// How it asks

#[tokio::test]
async fn a_second_call_ends_at_once() {
    let app = App::new().await;
    app.follow("news.example");
    app.web.put("news.example/favicon.ico", logo(1));
    let second = Mutex::new(None);
    let work = app.pictures.work(|| {
        second.lock().unwrap().replace(call(&app.pictures));
    });
    assert!(work.await.is_ok());
    assert_eq!(*second.lock().unwrap(), Some(true));
    // The next one works again, also after one that was given up.
    app.follow("late.example");
    let given_up = tokio::time::timeout(Duration::ZERO, app.pictures.work(|| ()));
    assert!(given_up.await.is_err());
    app.work().await;
    assert!(app.web.count("late.example") > 0);
}

#[tokio::test]
async fn two_requests_at_a_time_for_one_host() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    for n in 0..8 {
        let picture = format!("cdn.example/{n}.png");
        app.pictured(feed, &format!("news.example/{n}"), &picture, photo(n));
    }
    app.web.state().wait_for = 2;
    app.work().await;
    assert_eq!(app.web.asked().len(), 8);
    assert_eq!(app.web.state().most_for_host, 2);
}

#[tokio::test]
async fn four_requests_at_a_time_and_one_while_feeds_are_refreshed() {
    let app = App::new().await;
    for n in 0..8 {
        app.follow(&format!("site{n}.example"));
    }
    app.web.state().wait_for = 4;
    // Whoever may ask as well does so meanwhile.
    app.web.state().delay = Duration::from_millis(100);
    app.work().await;
    assert_eq!(app.web.state().most, 4);

    let app = App::new().await;
    for n in 0..4 {
        app.follow(&format!("site{n}.example"));
    }
    app.web.state().delay = Duration::from_millis(100);
    let other = url("http://other.example/feed");
    let _turn = app.pace.turn_in_refresh(&other, &FeedSource).await;
    app.work().await;
    assert_eq!(app.web.state().most, 1);
}

#[tokio::test]
async fn a_pause_of_the_host_holds_for_pages() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    for n in 0..4 {
        app.article(feed, &format!("http://news.example/{n}"), None);
        let busy = Reply::status(429).header("retry-after", "3600");
        app.web.put(&format!("news.example/{n}"), busy);
    }
    app.work().await;
    assert_eq!(app.web.asked().len(), 1);
    app.work().await;
    assert!(app.web.asked().is_empty(), "it holds in the next run too");
    assert!(app.pace.is_paused(&url("http://news.example/feed"), None));
}

/// `Pace` knows nothing of it after a start.
#[tokio::test]
async fn a_pause_from_before_the_start_holds() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.pause(feed);
    app.work().await;
    assert!(app.web.asked().is_empty());
    assert!(app.is_due(feed, SignedDuration::ZERO));
}

#[tokio::test]
async fn a_run_that_meets_a_broken_server_asks_it_once() {
    for broken in [Reply::status(500), Reply::body("").how(How::HangUp)] {
        let app = App::new().await;
        let feed = app.follow_with_icon("news.example").await;
        for n in 0..6 {
            let picture = format!("cdn.example/{n}.png");
            app.pictured(feed, &format!("news.example/{n}"), &picture, broken.clone());
        }
        app.work().await;
        assert_eq!(app.web.asked().len(), 1);
        app.work().await;
        assert_eq!(app.web.asked().len(), 1, "the next run asks again");
    }
}

#[tokio::test]
async fn a_site_that_fails_is_asked_once_for_its_icon() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.web.put("news.example/", Reply::status(503));
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/"]);
    assert!(!app.is_due(feed, DAY - SignedDuration::from_mins(1)));
}

// The limits of a day

impl App {
    /// Uses up what a feed may ask in a day.
    fn fill(&self, feed: Uuid, requests: usize) {
        for _ in 0..requests {
            let request = self.store.start_request(feed, Purpose::Icon, 0, self.now());
            assert!(request.unwrap().is_some());
        }
    }
}

#[tokio::test]
async fn the_limit_of_a_day_holds_after_a_restart() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.many(feed, "news.example", 5);
    // The icon took two, and three are left.
    app.fill(feed, 55);
    app.work().await;
    assert_eq!(app.web.asked().len(), 3);
    let app = app.restarted();
    app.work().await;
    assert!(app.web.asked().is_empty());
    app.wait(DAY);
    app.work().await;
    assert_eq!(app.web.asked().len(), 2);
}

#[tokio::test]
async fn a_run_ends_when_the_limits_leave_no_room() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    for n in 0..50_u128 {
        let one = Uuid::from_u128(n % 10);
        let most = 4 * MB;
        let request =
            app.store
                .start_request(one, Purpose::Background("a.example"), most, app.now());
        assert!(request.unwrap().is_some());
    }
    for n in 0..5 {
        let picture = format!("http://news.example/{n}.png");
        app.article(feed, &format!("http://news.example/{n}"), Some(&picture));
    }
    app.work().await;
    assert!(app.web.asked().is_empty());
    let other = app.follow_with_icon("other.example").await;
    assert!(app.icon(other).is_some(), "icons do not wait for the day");
}

#[tokio::test]
async fn one_feed_cannot_use_up_the_day_of_the_others() {
    let app = App::new().await;
    let greedy = app.follow_with_icon("greedy.example").await;
    let modest = app.follow_with_icon("modest.example").await;
    app.web.put("modest.example/1.png", photo(1));
    let picture = Some("http://modest.example/1.png");
    let article = app.article(modest, "http://modest.example/1", picture);
    app.fill(greedy, 58);
    for n in 0..5 {
        let picture = format!("http://greedy.example/{n}.png");
        app.article(
            greedy,
            &format!("http://greedy.example/{n}"),
            Some(&picture),
        );
    }
    app.work().await;
    assert_eq!(app.web.asked(), ["modest.example/1.png"]);
    assert!(app.thumbnail(article).is_some());
}

/// The feed says something else each time, always about somebody else.
#[tokio::test]
async fn new_addresses_in_each_refresh_do_not_ask_a_host_without_end() {
    let app = App::new().await;
    let feed = app.follow_with_icon("evil.example").await;
    for round in 0..15 {
        for n in 0..5 {
            let picture = format!("http://victim.example/{round}/{n}.png");
            app.article(feed, &format!("http://evil.example/{n}"), Some(&picture));
        }
        app.work().await;
    }
    assert_eq!(app.web.asked().len(), 58);
}

#[tokio::test]
async fn an_announced_size_costs_nothing() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let huge = Reply::body("tiny").how(How::Announce(1_000_001));
    app.web.put("news.example/favicon.ico", huge);
    app.work().await;
    assert_eq!(app.web.asked().len(), 3);
    app.assert_loaded(feed, 0);
}

#[tokio::test]
async fn a_picture_that_breaks_off_counts_with_what_was_read() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let half = Reply::body(vec![7; 5_000]).how(How::BreakOff(9_000));
    app.web.put("news.example/favicon.ico", half);
    app.work().await;
    app.assert_loaded(feed, 5_000);
}

#[tokio::test]
async fn a_picture_that_is_too_slow_counts_with_what_was_read() {
    let app = App::patient(Duration::from_secs(1)).await;
    let feed = app.follow("news.example");
    let slow = Reply::body(vec![7; 5_000]).how(How::Announce(9_000));
    app.web.put("news.example/favicon.ico", slow);
    app.work().await;
    app.assert_loaded(feed, 5_000);
}

/// It never says how much there will be.
#[tokio::test]
async fn a_picture_without_an_end_stops_at_1_mb() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let endless = Reply::body(vec![7; 10_000]).how(How::Endless);
    app.web.put("news.example/favicon.ico", endless);
    app.work().await;
    assert!(app.icon(feed).is_none());
    let has_room = |most| {
        app.store
            .what_is_full(feed, Purpose::Icon, most, app.now())
            .unwrap()
            .is_none()
    };
    assert!(!has_room(19 * MB));
    assert!(has_room(18 * MB), "only one piece more than allowed");
}

// Hostile sites

#[tokio::test]
async fn a_page_that_redirects_to_a_newspaper_gives_no_picture() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let article = app.article(feed, "http://news.example/1", None);
    app.web
        .put("news.example/1", Reply::to("http://paper.example/1"));
    let page = Reply::page("<meta property=og:image content=/p.png>");
    app.web.put("paper.example/1", page);
    app.web.put("paper.example/p.png", photo(1));
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/1", "paper.example/1"]);
    assert!(app.thumbnail(article).is_none());
}

#[tokio::test]
async fn nothing_at_home_is_asked() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let own = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://{}/a.png", own.local_addr().unwrap());
    let head = format!("<link rel=icon href={home}><link rel=icon href=/away.png>");
    app.web.put("news.example/", Reply::page(&head));
    app.web.put("news.example/away.png", Reply::to(&home));
    let article = app.article(feed, "http://news.example/1", None);
    let page = Reply::page(&format!("<meta property=og:image content={home}>"));
    app.web.put("news.example/1", page);
    app.work().await;
    assert!(app.icon(feed).is_none() && app.thumbnail(article).is_none());
    let came = tokio::time::timeout(Duration::from_millis(50), own.accept()).await;
    assert!(came.is_err());
    assert!(app.web.count("news.example/away.png") == 1);
}

#[tokio::test]
async fn a_byte_a_second_ends_at_the_time_limit() {
    let app = App::patient(Duration::from_secs(2)).await;
    app.follow("news.example");
    let drip = Reply::body(drawing(64, 64, 1)).how(How::Drip);
    app.web.put("news.example/", drip);
    let start = Instant::now();
    app.work().await;
    assert!(start.elapsed() < Duration::from_secs(60));
}

#[tokio::test]
async fn requests_say_nothing_about_the_user() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let page = Reply::page("<link rel=icon href=/i.png>").header("set-cookie", "id=1");
    app.web.put("news.example/", page);
    app.web.put("news.example/i.png", logo(1));
    app.article(
        feed,
        "http://news.example/1",
        Some("http://news.example/1.png"),
    );
    app.work().await;
    let requests = std::mem::take(&mut app.web.state().requests);
    assert_eq!(requests.len(), 3);
    for request in requests {
        assert!(!request.contains("cookie:"), "{request}");
        assert!(!request.contains("referer:"), "{request}");
    }
}

#[tokio::test]
async fn a_panic_in_a_decoder_costs_one_picture() {
    let app = App::new().await;
    app.web.put("news.example/a.png", logo(1));
    let room = Run::new(&app.pictures, &app.pictures.background)
        .unwrap()
        .room;
    let mut asker = app.asker(&room, app.follow("news.example"));
    let address = url("http://news.example/a.png");
    let panics: Make = |_| panic!("on purpose");
    let miss = asker.picture(&address, panics).await;
    assert!(matches!(miss, Err(Miss::Nothing)));
    assert!(asker.picture(&address, small::icon).await.is_ok());
}

// Without a network, and with a full disk

#[tokio::test]
async fn offline_nothing_counts_as_a_failure() {
    let app = App::new().await;
    let feeds = ["a", "b", "c", "d", "e"].map(|name| app.follow(&format!("{name}.example")));
    app.web.state().is_offline = true;
    for _ in 0..3 {
        app.work().await;
        for feed in feeds {
            assert!(app.is_due(feed, SignedDuration::ZERO));
        }
    }
    app.web.state().is_offline = false;
    for name in ["a", "b", "c", "d", "e"] {
        app.web.put(&format!("{name}.example/favicon.ico"), logo(1));
    }
    app.work().await;
    assert!(feeds.iter().all(|feed| app.icon(*feed).is_some()));
}

#[tokio::test]
async fn a_dead_site_counts_when_others_answer_before_and_after() {
    let app = App::new().await;
    let dead = app.follow("dead.example");
    let alive = app.follow("alive.example");
    app.web
        .put("dead.example/", Reply::body("").how(How::HangUp));
    app.web.put("alive.example/favicon.ico", logo(1));
    // The refresh before.
    app.pace.heard_from_outside();
    app.work().await;
    assert!(app.icon(alive).is_some());
    assert!(!app.is_due(dead, DAY - SignedDuration::from_mins(1)));
}

/// The feeds were refreshed just now, so there is a network. But it may have gone since then.
#[tokio::test]
async fn a_dead_site_that_is_alone_counts_the_second_time() {
    let app = App::new().await;
    let dead = app.follow("dead.example");
    app.web
        .put("dead.example/", Reply::body("").how(How::HangUp));
    app.pace.heard_from_outside();
    app.work().await;
    assert!(app.is_due(dead, SignedDuration::ZERO));
    app.pace.heard_from_outside();
    app.work().await;
    assert!(!app.is_due(dead, SignedDuration::from_hours(1)));
}

/// Until a run has heard what a site just said. With a shorter one a test would only show less.
const A_MOMENT: Duration = Duration::from_millis(50);

/// While "late" keeps the run busy.
async fn until_early_are_silent(app: &App) {
    app.web.until_asked("early", 3).await;
    app.web.until_asked("late", 1).await;
    tokio::time::sleep(A_MOMENT).await;
}

/// As after sleep: the sites that were asked just before must not wait a day for their next chance.
#[tokio::test(flavor = "multi_thread")]
async fn a_network_that_comes_back_in_the_middle_costs_no_site_its_icon() {
    let app = App::new().await;
    app.follow_dead("early", 3);
    app.follow("late.example");
    app.web.put("late.example/", Reply::body("").held());
    let back = async {
        until_early_are_silent(&app).await;
        app.web.release();
    };
    tokio::join!(app.work(), back);
    assert_eq!(app.web.count("early"), 3);
    assert_eq!(
        app.store.icon_jobs(app.now()).unwrap().len(),
        3,
        "still due"
    );
}

/// It was asked before there was a network, and somebody else answers before it is given up.
#[tokio::test(flavor = "multi_thread")]
async fn a_site_that_was_asked_offline_is_not_at_fault() {
    let app = App::new().await;
    let feed = app.follow("early.example");
    let silent = Reply::body("").how(How::HangUp).held();
    app.web.put("early.example/", silent);
    let back = async {
        app.web.until_asked("early", 1).await;
        app.pace.heard_from_outside();
        app.web.release();
    };
    tokio::join!(app.work(), back);
    assert!(app.is_due(feed, SignedDuration::ZERO));
}

/// As when the refresh after sleep finds the network while the run from before still waits for somebody.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_after_the_network_came_back_asks_the_silent_ones_again() {
    let app = App::new().await;
    app.follow_dead("early", 3);
    app.follow("late.example");
    // It keeps the run busy.
    app.web.put("late.example/", Reply::body("").held());
    let back = async {
        until_early_are_silent(&app).await;
        for n in 0..3 {
            app.web.put(&format!("early{n}.example/"), Reply::body(""));
            let icon = format!("early{n}.example/favicon.ico");
            app.web.put(&icon, logo(n));
        }
        app.pace.heard_from_outside();
        app.work().await;
        app.web.release();
    };
    tokio::join!(app.work(), back);
    let feeds = app.store.feed_infos().unwrap();
    let icons = feeds.iter().filter(|feed| feed.icon.is_some());
    assert_eq!(icons.count(), 3);
}

#[test]
fn whose_fault_a_silence_is() {
    let at = |seconds: i64| Timestamp::from_second(1_800_000_000 + seconds).unwrap();
    let silent = |start, end, known| Unreached {
        host: Host::of(&url("http://a.example/")),
        start: at(start),
        end: at(end),
        known,
    };
    for (known, last_answer, expected) in [
        (None, None, Fault::Ours),
        (Some(39), Some(39), Fault::Ours),
        (Some(40), Some(40), Fault::Unclear),
        (Some(99), Some(99), Fault::Unclear),
        // Somebody answered before, and again meanwhile or afterwards.
        (Some(40), Some(100), Fault::Host),
        (Some(99), Some(500), Fault::Host),
        // Not before: the network may have come back in between.
        (None, Some(120), Fault::Ours),
        (None, Some(131), Fault::Ours),
        (Some(39), Some(131), Fault::Ours),
    ] {
        let fault = silent(100, 130, known.map(at)).fault(last_answer.map(at));
        assert_eq!(fault, expected, "{known:?} {last_answer:?}");
    }
    // The computer slept meanwhile, or its clock was set back.
    let known = Some(at(99));
    let after_sleep = silent(100, 3_700, known).fault(Some(at(3_701)));
    assert_eq!(after_sleep, Fault::Ours);
    assert_eq!(silent(100, 50, known).fault(known), Fault::Ours);
}

/// Otherwise the same would be loaded after each refresh, and never kept.
#[tokio::test]
async fn nobody_is_asked_while_files_cannot_be_written() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.web.put("news.example/favicon.ico", logo(1));
    // As with a full disk, nothing can be made there.
    let folder = &app.pictures.tools.folder;
    fs::write(folder, "in the way").unwrap();
    app.work().await;
    assert!(app.web.asked().is_empty());
    fs::remove_file(folder).unwrap();
    app.work().await;
    assert!(app.icon(feed).is_some());
    assert_eq!(app.files().len(), 1, "the trial is gone");
}

#[tokio::test]
async fn a_disk_that_fills_up_ends_the_run_and_counts_nothing() {
    let app = App::new().await;
    let feeds = ["a", "b"].map(|name| {
        app.web.put(&format!("{name}.example/favicon.ico"), logo(1));
        app.follow(&format!("{name}.example"))
    });
    let room = Run::new(&app.pictures, &app.pictures.background)
        .unwrap()
        .room;
    fs::write(&app.pictures.tools.folder, "in the way").unwrap();
    let job = app.store.icon_jobs(app.now()).unwrap().remove(0);
    let found = app.asker(&room, feeds[0]).find(&Job::Icon(job)).await;
    assert!(matches!(found, Found::PutOff));
    assert!(room.asked().is_over);
}

// A few bad ones keep nobody else from theirs

/// The oldest feeds stand first.
#[tokio::test]
async fn dead_sites_keep_no_new_feed_from_its_icon() {
    for count in [6, 20, 40] {
        let app = App::new().await;
        app.follow_dead("dead", count);
        let feed = app.follow("new.example");
        app.web.put("new.example/favicon.ico", logo(1));
        app.work().await;
        assert!(app.icon(feed).is_some(), "{count}");
    }
}

#[tokio::test]
async fn dead_sites_keep_no_article_from_its_picture() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.follow_dead("dead", 20);
    let article = app.pictured(feed, "news.example/1", "news.example/1.png", photo(1));
    app.work().await;
    assert!(app.thumbnail(article).is_some());
}

/// Dead ones stand on both sides of it, and nothing else is there to do.
#[tokio::test]
async fn a_feed_between_dead_ones_gets_its_turn_in_a_later_run() {
    let app = App::new().await;
    app.follow_dead("old", 10);
    let feed = app.follow("news.example");
    app.web.put("news.example/favicon.ico", logo(1));
    app.follow_dead("young", 10);
    for _ in 0..3 {
        app.work().await;
    }
    assert!(app.icon(feed).is_some());
}

/// Each time others, which never answer. It may date its articles as it likes.
#[tokio::test]
async fn a_feed_with_silent_picture_servers_holds_nobody_back() {
    let app = App::new().await;
    let evil = app.follow_with_icon("evil.example").await;
    let good = app.follow_with_icon("good.example").await;
    app.name_silent(evil, "old", 8);
    let article = app.pictured(good, "good.example/1", "good.example/1.png", photo(1));
    app.name_silent(evil, "young", 8);
    app.work().await;
    assert!(app.thumbnail(article).is_some());
}

#[tokio::test]
async fn one_bad_answer_of_a_shared_host_costs_the_others_nothing() {
    for bad in [Reply::status(502), Reply::body("").how(How::HangUp)] {
        let app = App::new().await;
        let good = app.follow_with_icon("good.example").await;
        let evil = app.follow_with_icon("evil.example").await;
        let articles: Vec<_> = (0..10)
            .map(|n| {
                let picture = format!("cdn.example/{n}.png");
                app.pictured(good, &format!("good.example/{n}"), &picture, photo(n))
            })
            .collect();
        for n in 0..3 {
            let picture = format!("cdn.example/bad{n}.png");
            app.pictured(evil, &format!("evil.example/{n}"), &picture, bad.clone());
        }
        app.work().await;
        let missing = articles.iter().filter(|one| app.thumbnail(**one).is_none());
        assert_eq!(missing.count(), 0);
        assert_eq!(app.web.count("cdn.example/bad"), 1, "once for each feed");
    }
}

#[tokio::test]
async fn a_broken_shared_host_is_asked_by_three_feeds_and_one_with_429_by_one() {
    let home = Reply::to("http://private.example/");
    for (reply, expected) in [(Reply::status(502), 3), (home, 3), (Reply::status(429), 1)] {
        let app = App::new().await;
        let feeds = app.follow_all("site", 8).await;
        for (n, feed) in feeds.into_iter().enumerate() {
            let picture = format!("cdn.example/{n}.png");
            let link = format!("site{n}.example/1");
            app.pictured(feed, &link, &picture, reply.clone());
        }
        app.work().await;
        assert_eq!(app.web.asked().len(), expected, "{}", reply.status);
    }
}

/// Two may run when it breaks, and no more than one at a time after that.
#[tokio::test]
async fn a_host_that_fails_has_one_place_until_it_answers() {
    let app = App::new().await;
    let room = Run::new(&app.pictures, &app.pictures.background)
        .unwrap()
        .room;
    let host = Host::of(&url("http://cdn.example/"));
    let [bad, good] = [(); 2].map(|()| Uuid::now_v7());
    for (heard, expected) in [
        (Heard::Answer, 2),
        (Heard::Broken, 1),
        (Heard::Answer, 2),
        (Heard::BrokenFile, 1),
    ] {
        room.heard(&host, bad, heard);
        let places: Vec<_> = (0..3)
            .map_while(|_| room.place(&host, good, false).ok())
            .collect();
        assert_eq!(places.len(), expected);
    }
}

#[tokio::test]
async fn an_answer_in_between_ends_the_count_of_failures() {
    let app = App::new().await;
    let good = app.follow_with_icon("good.example").await;
    let mut articles = vec![];
    let bad = app.follow_all("bad", 5).await;
    for (n, feed) in bad.into_iter().enumerate() {
        let picture = format!("cdn.example/bad{n}.png");
        app.pictured(
            feed,
            &format!("bad{n}.example/1"),
            &picture,
            Reply::status(502),
        );
        for m in 0..3 {
            let picture = format!("cdn.example/{n}{m}.png");
            let link = format!("good.example/{n}{m}");
            articles.push(app.pictured(good, &link, &picture, photo(m)));
        }
    }
    app.work().await;
    let missing = articles.iter().filter(|one| app.thumbnail(**one).is_none());
    assert_eq!(missing.count(), 0);
}

/// The bad feeds name a new picture before each run, and the newest come first.
#[tokio::test]
async fn feeds_that_failed_come_after_the_others_in_the_next_run() {
    for (status, feeds, runs) in [(429, 1, 2), (502, 3, 2), (429, 3, 4)] {
        let app = App::new().await;
        let good = app.follow_with_icon("good.example").await;
        let bad = app.follow_all("bad", feeds).await;
        let article = app.pictured(good, "good.example/1", "cdn.example/1.png", photo(1));
        for run in 0..runs {
            for (n, feed) in bad.iter().enumerate() {
                let picture = format!("cdn.example/bad{n}-{run}.png");
                let link = format!("bad{n}.example/{run}");
                app.pictured(*feed, &link, &picture, Reply::status(status));
            }
            app.work().await;
        }
        assert!(app.thumbnail(article).is_some(), "{feeds} with {status}");
    }
}

/// The servers of one feed are silent, and the feeds at the other end want a pause or have used up their day.
#[tokio::test]
async fn the_extra_tries_are_for_those_who_can_be_asked() {
    for is_paused in [true, false] {
        let app = App::new().await;
        let good = app.follow_with_icon("good.example").await;
        let evil = app.follow_with_icon("evil.example").await;
        let others = app.follow_all("other", 8).await;
        let of_others = |side: &str| {
            for (n, feed) in others.iter().enumerate() {
                let link = format!("other{n}.example/{side}");
                app.pictured(*feed, &link, &format!("{link}.png"), photo(2));
            }
        };
        app.name_silent(evil, "a", 8);
        of_others("b");
        let article = app.pictured(good, "good.example/1", "good.example/1.png", photo(1));
        of_others("c");
        app.name_silent(evil, "d", 8);
        for feed in &others {
            match is_paused {
                true => app.pause(*feed),
                false => app.fill(*feed, 58),
            }
        }
        app.work().await;
        assert!(app.thumbnail(article).is_some(), "{is_paused}");
        assert_eq!(app.web.count("other"), 0);
    }
}

#[tokio::test]
async fn the_extra_tries_are_first_for_those_who_did_not_fail_before() {
    let app = App::new().await;
    let good = app.follow_with_icon("good.example").await;
    let evil = app.follow_with_icon("evil.example").await;
    let failed = app.follow_all("failed", 4).await;
    for (n, feed) in failed.iter().enumerate() {
        app.name_silent(*feed, &format!("old{n}"), 1);
    }
    app.work().await;
    for (n, feed) in failed.iter().enumerate() {
        app.name_silent(*feed, &format!("new{n}"), 1);
    }
    let article = app.pictured(good, "good.example/1", "good.example/1.png", photo(1));
    app.name_silent(evil, "evil", 8);
    app.work().await;
    assert!(app.thumbnail(article).is_some());
}

/// A site with two icons, of which the first gives this. Gives the feed too.
async fn two_icons(first: Reply) -> (App, Uuid) {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.serve_two_icons(first);
    app.work().await;
    (app, feed)
}

/// The site itself is there, and only this link is broken.
#[tokio::test]
async fn an_icon_that_leads_home_does_not_keep_the_next_one_away() {
    for home in ["http://private.example/", "http://192.168.1.1/"] {
        let (app, feed) = two_icons(Reply::to(home)).await;
        assert_eq!(
            app.web.asked()[1..],
            ["news.example/a.png", "news.example/b.png"]
        );
        assert_eq!(app.icon(feed), Some(icon_file(1)));
    }
}

/// The site answers, and only this file is broken. Other failures may mean that it has too much to do.
#[tokio::test]
async fn a_broken_icon_does_not_keep_the_next_one_away() {
    for status in [500, 502, 503, 504, 429] {
        let (app, feed) = two_icons(Reply::status(status)).await;
        let icon = (status == 500).then(|| icon_file(1));
        assert_eq!(app.icon(feed), icon, "{status}");
    }
}

/// The broken one counts for the host, and it must not be closed before one feed got to the good one.
#[tokio::test]
async fn many_feeds_of_one_site_get_past_its_broken_icon() {
    let app = App::new().await;
    let feeds: Vec<_> = (0..12)
        .map(|n| {
            let feed = url(&format!("http://news.example/feed{n}"));
            let site = url("http://news.example/");
            app.store.add_feed(&feed, "A", Some(&site)).unwrap()
        })
        .collect();
    app.serve_two_icons(Reply::status(500));
    app.work().await;
    let with_icon = feeds.iter().filter(|feed| app.icon(**feed).is_some());
    assert_eq!(with_icon.count(), 12);
}

#[tokio::test]
async fn a_home_page_that_breaks_closes_its_host_for_the_feed() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.web.put("news.example/", Reply::status(500));
    app.offer(feed, "news.example/cover.png");
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/"]);
}

/// As podcasts do.
#[tokio::test]
async fn a_shared_host_whose_icons_are_broken_is_asked_by_three_of_forty_feeds() {
    let app = App::new().await;
    for n in 0..40 {
        let feed = app.follow(&format!("site{n}.example"));
        let picture = format!("cdn.example/{n}.png");
        app.web.put(&picture, Reply::status(500));
        app.offer(feed, &picture);
    }
    app.work().await;
    assert_eq!(app.web.count("cdn.example/"), 3);
}

/// The login page of a hotel, or a site that is for sale. Each has an icon of its own.
#[tokio::test]
async fn a_page_on_another_host_does_not_replace_a_good_icon() {
    for (to, is_kept) in [
        ("http://hotel.example/login", true),
        ("http://login.news.example/", true),
        ("http://www.news.example/", false),
        ("http://news.example/en/", false),
    ] {
        let app = App::new().await;
        let feed = app.follow_with_icon("news.example").await;
        let page = to.trim_start_matches("http://");
        app.web.put("news.example/", Reply::to(to));
        let head = "<link rel=icon href=http://cdn.example/new.png>";
        app.web.put(page, Reply::page(head));
        app.web.put("cdn.example/new.png", logo(2));
        // Else the feed's own picture would come in its place.
        app.offer(feed, "cdn.example/feed.png");
        app.web.put("cdn.example/feed.png", logo(3));
        app.wait(DAY * 30);
        app.work().await;
        assert_eq!(app.web.count("cdn.example/"), usize::from(!is_kept), "{to}");
        let expected = if is_kept { 1 } else { 2 };
        assert_eq!(app.icon(feed), Some(icon_file(expected)), "{to}");
        // It is not a month until the site is asked again.
        assert_eq!(app.is_due(feed, DAY), is_kept, "{to}");
    }
}

/// Many sites live elsewhere than their feed says.
#[tokio::test]
async fn a_page_on_another_host_gives_the_first_icon_and_replaces_a_blank_one() {
    for had_blank in [false, true] {
        let app = App::new().await;
        let feed = app.follow("news.example");
        if had_blank {
            app.had_icon(feed, &filled(64, 64, [255; 3]));
            app.wait(DAY * 30);
        }
        app.web
            .put("news.example/", Reply::to("http://moved.example/"));
        app.web.put("moved.example/", Reply::page(""));
        app.web.put("moved.example/favicon.ico", logo(1));
        app.work().await;
        assert_eq!(app.icon(feed), Some(icon_file(1)), "{had_blank}");
    }
}

/// Stored before such an icon was refused.
#[tokio::test]
async fn an_old_icon_that_shows_nothing_goes_when_there_is_no_other() {
    for status in [404, 500] {
        let app = App::new().await;
        let feed = app.follow("news.example");
        app.had_icon(feed, &filled(64, 64, [255; 3]));
        app.web.put("news.example/", Reply::status(status));
        app.wait(DAY * 30);
        app.work().await;
        assert_eq!(app.icon(feed), None, "{status}");
        // It waits as after any other failure.
        assert!(!app.is_due(feed, DAY / 2));
        assert!(app.is_due(feed, DAY));
    }
}

/// In its square copy the line is an even smaller part.
#[tokio::test]
async fn a_wide_icon_with_a_thin_line_stays_while_its_site_is_down() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let mut wide = RgbaImage::new(64, 16);
    for x in 0..5 {
        wide.put_pixel(x, 5, Rgba([0, 0, 0, 255]));
    }
    app.web
        .put("news.example/apple-touch-icon.png", Reply::body(png(&wide)));
    app.work().await;
    let icon = app.icon(feed);
    assert!(icon.is_some());
    app.web.put("news.example/", Reply::status(500));
    app.wait(DAY * 30);
    app.work().await;
    assert_eq!(app.icon(feed), icon);
}

/// The feed named the logo of Medium, which does not count any more, and nobody else may be asked.
#[tokio::test]
async fn an_old_icon_goes_when_the_feed_names_none_and_no_page_may_be_asked() {
    let app = App::new().await;
    let feed = app.follow("medium.com");
    app.offer(feed, "cdn.example/logo.png");
    app.web.put("cdn.example/logo.png", logo(1));
    app.work().await;
    assert_eq!(app.icon(feed), Some(icon_file(1)));
    app.store.set_offered_picture(feed, None).unwrap();
    app.wait(DAY * 30);
    app.work().await;
    assert_eq!(app.icon(feed), None);
}

/// The picture of the feed is only away.
#[tokio::test]
async fn a_picture_that_cannot_be_had_keeps_the_old_icon() {
    let gone = [
        Reply::status(404),
        Reply::status(500),
        Reply::page("Please log in"),
        Reply::body("").how(How::HangUp),
    ];
    for reply in gone {
        let app = App::new().await;
        let feed = app.follow("medium.com");
        app.offer(feed, "cdn.example/logo.png");
        app.web.put("cdn.example/logo.png", logo(1));
        app.work().await;
        app.web.put("cdn.example/logo.png", reply);
        app.wait(DAY * 30);
        app.work().await;
        assert_eq!(app.icon(feed), Some(icon_file(1)));
    }
}

/// Before a guest logs in, a hotel may lead all names to itself.
#[tokio::test]
async fn a_name_that_leads_home_counts_as_silent() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.pictured(feed, "news.example/1", "private.example/1.png", photo(1));
    app.work().await;
    assert!(app.web.asked().is_empty());
    let jobs = app.store.thumbnail_jobs(app.now(), app.now()).unwrap();
    assert_eq!(jobs.len(), 1, "it is still to be done");
}

/// Otherwise its site would be asked after each refresh.
#[tokio::test]
async fn an_icon_that_always_leads_home_counts_the_second_time() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let page = Reply::page("<link rel=icon href=/a.png>");
    app.web.put("news.example/", page);
    let home = Reply::to("http://private.example/");
    for path in ["a.png", "favicon.ico", "apple-touch-icon.png"] {
        app.web.put(&format!("news.example/{path}"), home.clone());
    }
    for _ in 0..3 {
        app.pace.heard_from_outside();
        app.work().await;
    }
    assert!(!app.is_due(feed, SignedDuration::from_hours(1)));
}

/// Another hotel leads what is asked to its login page. The refreshes follow each other quickly.
#[tokio::test]
async fn a_picture_that_leads_home_is_asked_again() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let to = Reply::to("http://private.example/login");
    let article = app.pictured(feed, "news.example/1", "news.example/1.png", to);
    for _ in 0..4 {
        app.work().await;
    }
    app.web.put("news.example/1.png", photo(1));
    app.work().await;
    assert!(app.thumbnail(article).is_some());
}

#[tokio::test]
async fn offline_only_a_few_are_tried() {
    let app = App::new().await;
    for n in 0..30 {
        app.follow(&format!("site{n}.example"));
    }
    app.web.state().is_offline = true;
    app.work().await;
    let lost = app.web.state().lost;
    // The client may ask each a second time.
    assert!((3..=2 * (AT_ONCE + PROBES)).contains(&lost), "{lost}");
}

/// The tool that loads the icons of the catalogue relies on it: it calls again while somebody was not asked.
#[tokio::test]
async fn the_next_run_asks_the_others_before_those_that_were_silent() {
    let app = App::new().await;
    // The first ones are asked, and then a few from the end.
    app.follow_dead("first", 6);
    let feed = app.follow("news.example");
    app.follow_dead("last", 6);
    app.web.put("news.example/favicon.ico", logo(1));
    app.work().await;
    let left = app.store.icons_left(app.now()).unwrap();
    assert!(left.unasked.contains(&feed), "the run ended early");
    app.work().await;
    assert!(app.icon(feed).is_some());
    let left = app.store.icons_left(app.now()).unwrap();
    assert!(left.unasked.is_empty());
}

/// The network went a moment ago, and the runs follow each other quickly.
#[tokio::test]
async fn a_doubt_needs_an_answer_of_somebody_since_then() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.pace.heard_from_outside();
    app.web.state().is_offline = true;
    for _ in 0..3 {
        app.work().await;
        assert!(app.is_due(feed, SignedDuration::ZERO));
    }
}

// What a run does with what it learns

#[tokio::test]
async fn a_new_feed_does_not_wait_for_all_thumbnails() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.many(feed, "news.example", 15);
    app.web.put("late.example/favicon.ico", logo(1));
    app.web.state().delay = Duration::from_millis(50);
    let late = Mutex::new(None);
    let work = app.pictures.work(|| {
        late.lock().unwrap().get_or_insert_with(|| {
            call(&app.pictures);
            app.follow("late.example")
        });
    });
    assert!(work.await.is_ok());
    let asked = app.web.asked();
    let place = asked.iter().position(|one| one == "late.example/").unwrap();
    assert!(place < 10, "{asked:?}");
    assert_eq!(asked.len(), 18, "the thumbnails come too");
}

#[tokio::test]
async fn a_feed_that_was_left_meanwhile_is_not_asked() {
    let app = App::new().await;
    let feeds: Vec<_> = (0..12)
        .map(|n| {
            app.web
                .put(&format!("site{n}.example/favicon.ico"), logo(n));
            app.follow(&format!("site{n}.example"))
        })
        .collect();
    app.web.state().delay = Duration::from_millis(50);
    let work = app.pictures.work(|| drop(app.store.remove_feed(feeds[11])));
    assert!(work.await.is_ok());
    assert_eq!(app.web.count("site10.example"), 3);
    assert_eq!(app.web.count("site11.example"), 0);
}

#[tokio::test]
async fn icons_do_not_wait_for_a_day_that_is_full_of_thumbnails() {
    let app = App::new().await;
    let room = Run::new(&app.pictures, &app.pictures.background)
        .unwrap()
        .room;
    let host = Host::of(&url("http://news.example/"));
    room.asked().is_day_full = true;
    room.asked().full_hosts.insert(host.clone());
    let feed = Uuid::now_v7();
    assert!(room.place(&host, feed, true).is_ok());
    assert!(room.place(&host, feed, false).is_err());
}

#[tokio::test]
async fn who_answered_after_a_redirect_counts_too() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    for n in 0..999_u128 {
        let one = Uuid::from_u128(n % 17);
        let request =
            app.store
                .start_request(one, Purpose::Background("cdn.example"), 0, app.now());
        assert!(request.unwrap().is_some());
    }
    let to = Reply::to("http://cdn.example/1.png");
    app.pictured(feed, "news.example/1", "news.example/1.png", to);
    app.web.put("cdn.example/1.png", photo(1));
    let full = || {
        app.store
            .what_is_full(feed, Purpose::Background("cdn.example"), 0, app.now())
            .unwrap()
    };
    assert!(full().is_none());
    app.work().await;
    assert_eq!(full(), Some(Full::Host));
}

#[tokio::test]
async fn after_429_the_next_run_asks_again() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let busy = Reply::status(429);
    let article = app.pictured(feed, "news.example/1", "news.example/1.png", busy);
    app.work().await;
    assert!(app.thumbnail(article).is_none());
    assert!(app.pictures.background.calls().failed.contains(&feed));
    app.web.put("news.example/1.png", photo(1));
    app.work().await;
    assert!(app.thumbnail(article).is_some());
    assert!(
        app.pictures.background.calls().failed.is_empty(),
        "it comes first again"
    );
}

#[tokio::test]
async fn a_page_that_is_no_html_names_no_picture() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    app.article(feed, "http://news.example/1", None);
    let page = Reply::body("<head><meta property=og:image content=/p.png></head>");
    app.web.put(
        "news.example/1",
        page.header("content-type", "application/json"),
    );
    app.web.put("news.example/p.png", photo(1));
    app.work().await;
    assert_eq!(app.web.asked(), ["news.example/1"]);
}

#[tokio::test]
async fn an_error_of_the_database_ends_the_run_with_it() {
    let app = App::new().await;
    app.follow("news.example");
    app.web.put("news.example/favicon.ico", logo(1));
    let mut run = Run::new(&app.pictures, &app.pictures.background).unwrap();
    let room = run.room.clone();
    let mut teller = Teller {
        lane: &app.pictures.background,
        news: || (),
        is_news: true,
    };
    // While the first request waits for its answer.
    app.web.state().delay = Duration::from_millis(100);
    room.asked().error = Some(StoreError::NotFound);
    let result = run.look(&mut teller).await;
    assert!(matches!(result, Err(StoreError::NotFound)));
}

/// The old one must not stand there for 30 days.
#[tokio::test]
async fn a_picture_that_the_feed_names_meanwhile_becomes_the_icon() {
    let app = App::new().await;
    let feed = app.follow("ana.substack.com");
    let [old, new] = ["old", "new"].map(|name| url(&format!("http://cdn.example/{name}.png")));
    app.store.set_offered_picture(feed, Some(&old)).unwrap();
    app.web.put("cdn.example/old.png", logo(1));
    app.web.put("cdn.example/new.png", logo(2));
    app.web.state().delay = Duration::from_millis(200);
    let change = async {
        app.web.until_asked("cdn.example/old.png", 1).await;
        app.store.set_offered_picture(feed, Some(&new)).unwrap();
        // As the app does after a refresh.
        call(&app.pictures);
    };
    tokio::join!(app.work(), change);
    assert_eq!(app.icon(feed), Some(icon_file(2)));
}

// Telling, reading and cleaning

#[tokio::test]
async fn news_come_at_most_so_often_and_never_too_late() {
    let mut app = App::new().await;
    let tell = Duration::from_millis(700);
    app.pictures.background.tell = tell;
    for n in 0..10 {
        app.web
            .put(&format!("site{n}.example/favicon.ico"), logo(n));
        app.follow(&format!("site{n}.example"));
    }
    let told = Mutex::new(vec![]);
    let icons = || {
        let infos = app.store.feed_infos().unwrap();
        infos.iter().filter(|info| info.icon.is_some()).count()
    };
    let work = app.pictures.work(|| {
        told.lock().unwrap().push((Instant::now(), icons()));
    });
    assert!(work.await.is_ok());
    let told = told.into_inner().unwrap();
    assert_eq!(told.last().unwrap().1, 10, "the last ones too");
    for two in told.windows(2) {
        assert!(two[1].0 - two[0].0 >= tell);
    }
    // Without anything new, nobody is told.
    let quiet = app.pictures.work(|| panic!("no news"));
    assert!(quiet.await.is_ok());
}

#[tokio::test]
async fn a_call_does_not_wait_until_news_may_be_told() {
    let mut app = App::new().await;
    // The test ends before that.
    let tell = Duration::from_secs(600);
    app.pictures.background.tell = tell;
    app.pictures.background.calls().last_news = Some(Instant::now());
    for n in 0..2 {
        let host = format!("site{n}.example");
        app.web.put(&format!("{host}/favicon.ico"), logo(n));
    }
    app.follow("site0.example");
    let calls = async {
        app.until_icons(1).await;
        // Until the run has ended, and waits to tell of it.
        tokio::time::sleep(A_MOMENT).await;
        app.follow("site1.example");
        app.work().await;
        app.until_icons(2).await;
    };
    tokio::select! {
        _ = app.pictures.work(|| ()) => panic!("there is news to tell"),
        () = calls => {}
    }
}

/// The pictures are there, so a list that is open has to hear of them.
#[tokio::test]
async fn news_are_told_when_the_run_ends_with_an_error() {
    let mut app = App::new().await;
    let tell = Duration::from_millis(500);
    app.pictures.background.tell = tell;
    let start = Instant::now();
    app.pictures.background.calls().last_news = Some(start);
    app.follow("news.example");
    app.web.put("news.example/favicon.ico", logo(1));
    app.follow("slow.example");
    app.web.put("slow.example/", Reply::body("").held());
    let breaks = async {
        app.until_icons(1).await;
        app.store.lose_picture_requests();
        app.web.release();
    };
    let told = Mutex::new(vec![]);
    let work = app
        .pictures
        .work(|| told.lock().unwrap().push(start.elapsed()));
    let (result, ()) = tokio::join!(work, breaks);
    assert!(result.is_err());
    let told = told.into_inner().unwrap();
    assert_eq!(told.len(), 1);
    assert!(told[0] >= tell, "not more often than at other times");
}

#[tokio::test]
async fn only_what_we_wrote_is_read() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let file = app.icon(feed).unwrap();
    assert!(app.pictures.read(file).is_some());
    assert!(app.pictures.read([0; 32]).is_none());
    let path = app.pictures.tools.path(file);
    fs::write(path, drawing(64, 64, 9)).unwrap();
    assert!(app.pictures.read(file).is_none(), "another picture");
}

#[tokio::test]
async fn files_that_nobody_names_go_after_24_hours_and_others_stay() {
    let app = App::new().await;
    // There is no folder yet.
    app.pictures.clean(app.now()).unwrap();
    let feed = app.follow_with_icon("news.example").await;
    let named = file_name(app.icon(feed).unwrap());
    let folder: &Path = &app.pictures.tools.folder;
    let lost = [file_name([1; 32]), "a.tmp".into()];
    for name in lost.iter().map(String::as_str).chain(["notes.txt"]) {
        fs::write(folder.join(name), "x").unwrap();
    }
    let hours = |count| Timestamp::now() + SignedDuration::from_hours(count);
    app.pictures.clean(hours(23)).unwrap();
    assert_eq!(app.files().len(), 4);
    app.pictures.clean(hours(25)).unwrap();
    let mut left = app.files();
    left.sort();
    let mut expected = [named, "notes.txt".into()];
    expected.sort();
    assert_eq!(left, expected);
}

/// The user emptied the folder, or moved only the database to another computer.
#[tokio::test]
async fn pictures_whose_files_are_gone_are_loaded_again() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let articles = [1, 2].map(|n| {
        let picture = format!("news.example/{n}.png");
        app.pictured(feed, &format!("news.example/{n}"), &picture, photo(n))
    });
    app.work().await;
    let [gone, stays] = articles.map(|article| app.thumbnail(article).unwrap());
    let icon = app.icon(feed).unwrap();
    for file in [gone, icon] {
        fs::remove_file(app.pictures.tools.path(file)).unwrap();
    }
    app.web.asked();
    app.pictures.clean(app.now()).unwrap();
    assert_eq!(app.icon(feed), None);
    assert_eq!(app.thumbnail(articles[0]), None);
    assert_eq!(app.thumbnail(articles[1]), Some(stays));
    app.work().await;
    let mut asked = app.web.asked();
    asked.sort();
    let expected = ["", "1.png", "apple-touch-icon.png"].map(|path| format!("news.example/{path}"));
    assert_eq!(asked, expected);
    assert!(app.pictures.read(gone).is_some() && app.pictures.read(icon).is_some());

    // All of them, with the folder.
    fs::remove_dir_all(&app.pictures.tools.folder).unwrap();
    app.pictures.clean(app.now()).unwrap();
    app.work().await;
    assert_eq!(app.files().len(), 3);
}

/// The disk with the pictures is away.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_leads_nowhere_makes_nobody_forget() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let folder = &app.pictures.tools.folder;
    fs::rename(folder, folder.with_extension("away")).unwrap();
    std::os::unix::fs::symlink(folder.with_extension("nowhere"), folder).unwrap();
    assert!(app.pictures.clean(app.now()).is_err());
    assert!(app.icon(feed).is_some());
}

/// As after a power cut.
#[tokio::test]
async fn an_empty_file_counts_as_gone() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let icon = app.icon(feed).unwrap();
    fs::write(app.pictures.tools.path(icon), "").unwrap();
    app.pictures.clean(app.now()).unwrap();
    app.work().await;
    assert!(app.pictures.read(icon).is_some());
}

#[tokio::test]
async fn pictures_stay_for_30_days_and_those_of_the_newest_longer() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let save = |numbers: std::ops::Range<u32>| {
        for n in numbers {
            let link = format!("news.example/{n}");
            app.pictured(feed, &link, &format!("news.example/{n}.png"), photo(n));
        }
    };
    save(0..1);
    app.work().await;
    save(1..21);
    app.work().await;
    assert_eq!(app.files().len(), 22);
    app.pictures.clean(app.now() + DAY * 29).unwrap();
    assert_eq!(app.files().len(), 22);
    app.pictures.clean(app.now() + DAY * 31).unwrap();
    assert_eq!(app.files().len(), 21);
}

/// What came of the first job is not kept then.
#[tokio::test]
async fn a_feed_that_names_another_picture_is_another_job() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    let key = || Job::Icon(app.store.icon_jobs(app.now()).unwrap().remove(0)).key();
    let before = key();
    assert!(before == key());
    app.offer(feed, "news.example/feed.png");
    assert!(before != key());
}

/// The app runs it in a task.
#[test]
fn the_work_may_move_between_threads() {
    fn is_send(_: impl Send) {}
    fn check(pictures: &Pictures) {
        is_send(pictures.work(|| ()));
        is_send(pictures.work_in_view(|| ()));
    }
    let _ = check;
}

#[test]
fn a_thumbnail_above_40_kb_is_not_kept() {
    let mut last = 1_u32;
    let noise = RgbImage::from_fn(216, 144, |_, _| {
        // Any numbers without a pattern.
        last = last.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [red, green, blue, _] = last.to_be_bytes();
        Rgb([red, green, blue])
    });
    let mut bytes = vec![];
    let to = &mut Cursor::new(&mut bytes);
    noise.write_to(to, image::ImageFormat::Png).unwrap();
    let copy = small::thumbnail(&bytes).unwrap();
    assert!(copy.bytes.len() > MAX_THUMBNAIL, "{}", copy.bytes.len());
    assert!(kept_thumbnail(&bytes).is_none());
    assert!(kept_thumbnail(&drawing(216, 144, 1)).is_some());
}

// In view

impl App {
    /// The user scrolled to these cards and rests there, until all is done.
    async fn see(&self, cards: &[Uuid]) {
        if self.pictures.see(cards) {
            self.in_view().await;
        }
    }

    async fn in_view(&self) {
        let work = self.pictures.work_in_view(|| ());
        let done = tokio::time::timeout(Duration::from_secs(60), work).await;
        assert!(done.expect("it ends").is_ok());
    }

    /// Writes down so many requests of now for what is in view.
    fn fill_view(&self, feed: Uuid, requests: usize) {
        for _ in 0..requests {
            let purpose = Purpose::InView("other.example");
            let request = self.store.start_request(feed, purpose, 0, self.now());
            assert!(request.unwrap().is_some());
        }
    }

    fn with_picture(&self, articles: &[Uuid]) -> usize {
        let cards = self.store.card_pictures(articles).unwrap();
        cards.iter().filter(|card| card.thumbnail.is_some()).count()
    }
}

#[tokio::test]
async fn an_old_article_gets_its_picture_when_the_user_scrolls_to_it() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 30);
    app.work().await;
    app.work().await;
    assert_eq!(app.with_picture(&all), 20, "however often it looks");
    app.web.asked();
    app.see(&all[..4]).await;
    assert_eq!(app.with_picture(&all[..4]), 4);
    assert_eq!(app.web.asked().len(), 4, "only those");
    app.see(&all[..4]).await;
    assert!(app.web.asked().is_empty());
}

#[tokio::test]
async fn all_pages_in_view_are_read() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let page = |n: u32| {
        let head = format!("<meta property=og:image content=/{n}.png>");
        app.web
            .put(&format!("news.example/{n}"), Reply::page(&head));
        app.web.put(&format!("news.example/{n}.png"), photo(n));
        app.article(feed, &format!("http://news.example/{n}"), None)
    };
    let all: Vec<_> = (0..40).map(page).collect();
    app.see(&all[..12]).await;
    assert_eq!(app.with_picture(&all[..12]), 12);
}

/// Also when both want the same host.
#[tokio::test]
async fn what_is_in_view_goes_before_the_background() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 30);
    app.web.state().delay = Duration::from_millis(30);
    let scrolls = async {
        app.web.until_asked("news.example", 3).await;
        app.see(&all[..6]).await;
        app.web.state().asked.clone()
    };
    let ((), asked) = tokio::join!(app.work(), scrolls);
    let is_old = |one: &String| (0..6).any(|n| *one == format!("news.example/{n}.png"));
    let first = asked.iter().position(is_old).unwrap();
    let last = asked.iter().rposition(is_old).unwrap();
    assert!(first <= 6, "{asked:?}");
    assert!(last - first < 8, "the background waits: {asked:?}");
    assert_eq!(app.with_picture(&all), 26, "and goes on then");
    assert_eq!(app.web.state().most_for_host, 2, "for both together");
}

#[tokio::test]
async fn what_has_left_the_view_is_forgotten() {
    for next in [20..21, 0..0] {
        let app = App::new().await;
        let feed = app.follow_with_icon("news.example").await;
        let all = app.many(feed, "news.example", 41);
        for n in 0..10 {
            app.web
                .put(&format!("news.example/{n}.png"), photo(n).held());
        }
        let scrolls = async {
            app.web.until_asked("news.example", 1).await;
            app.see(&all[next.clone()]).await;
            app.web.release();
        };
        tokio::join!(app.see(&all[..10]), scrolls);
        assert_eq!(app.web.asked().len(), 1 + next.len());
        assert_eq!(app.with_picture(&all[next.clone()]), next.len());
    }
}

#[tokio::test]
async fn both_together_ask_for_a_picture_once() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 8);
    app.web.put("news.example/7.png", photo(7).held());
    let told = AtomicU64::new(0);
    let scrolls = async {
        // The background has it already.
        app.web.until_asked("news.example/7.png", 1).await;
        app.bury(feed, "news.example");
        assert!(app.pictures.see(&all[7..]));
        let work = app.pictures.work_in_view(|| {
            told.fetch_add(1, Ordering::Relaxed);
        });
        let release = async {
            tokio::time::sleep(A_MOMENT).await;
            app.web.release();
        };
        let (done, ()) = tokio::join!(work, release);
        done.unwrap();
        assert_eq!(app.with_picture(&all[7..]), 1);
    };
    tokio::join!(app.work(), scrolls);
    assert_eq!(app.web.count("news.example/7.png"), 1);
    assert_eq!(told.into_inner(), 1, "the list hears of it soon");
}

/// The list of the background is from before.
#[tokio::test]
async fn the_background_does_not_ask_again_for_what_was_in_view() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 12);
    app.web.put("news.example/11.png", photo(11).held());
    let scrolls = async {
        app.web.until_asked("news.example/11.png", 1).await;
        let other = app.follow("other.example");
        let old = app.many(other, "other.example", 21);
        app.bury(feed, "news.example");
        app.see(&[&all[..5], &old[..1]].concat()).await;
        assert_eq!(app.with_picture(&all[..5]), 5);
        app.web.release();
    };
    tokio::join!(app.work(), scrolls);
    let mut asked = app.web.asked();
    asked.retain(|one| one.starts_with("news.example/") && one.ends_with(".png"));
    asked.sort();
    let count = asked.len();
    asked.dedup();
    assert_eq!((asked.len(), count), (12, 12));
}

#[tokio::test]
async fn in_a_full_minute_the_view_waits_and_the_background_goes_on() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 22);
    app.fill_view(Uuid::from_u128(1), 200);
    let later = async {
        app.work().await;
        assert_eq!(app.with_picture(&all), 20);
        assert_eq!(app.web.asked().len(), 20);
        app.wait(SignedDuration::from_mins(1));
        // It sleeps for as long as the real clock says.
        app.pictures.see(&all[..2]);
    };
    tokio::join!(app.see(&all[..2]), later);
    assert_eq!(app.with_picture(&all), 22);
}

/// Who scrolls on meanwhile gets what is in view by then.
#[tokio::test]
async fn a_view_that_waits_for_the_next_minute_can_change() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 22);
    app.fill_view(Uuid::from_u128(1), 200);
    let later = async {
        tokio::time::sleep(A_MOMENT).await;
        app.wait(SignedDuration::from_mins(1));
        assert!(!app.pictures.see(&all[1..2]), "one runs");
    };
    tokio::join!(app.see(&all[..1]), later);
    assert_eq!(app.web.asked(), ["news.example/1.png"]);
}

#[tokio::test]
async fn the_day_of_the_view_holds_after_a_restart_and_is_its_own() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 25);
    for _ in 0..3 {
        app.fill_view(feed, 200);
        app.wait(SignedDuration::from_mins(2));
    }
    app.see(&all[..5]).await;
    let app = app.restarted();
    app.see(&all[..5]).await;
    assert!(app.web.asked().is_empty());
    app.work().await;
    assert_eq!(app.web.asked().len(), 20);
    app.wait(DAY);
    app.see(&all[..5]).await;
    assert_eq!(app.with_picture(&all), 25);
}

/// As a script in the UI could.
#[tokio::test]
async fn calls_without_a_pause_ask_no_more_than_the_minute_allows() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 120);
    app.fill_view(Uuid::from_u128(1), 170);
    let calls = async {
        for n in 0..200 {
            app.pictures.see(&all[n % 50..]);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        app.pictures.see(&[]);
    };
    app.pictures.see(&all);
    let (done, ()) = tokio::join!(app.pictures.work_in_view(|| ()), calls);
    done.unwrap();
    let count = app.web.asked().len();
    assert!((20..=30).contains(&count), "{count}");
}

#[tokio::test]
async fn one_call_names_at_most_50_cards() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 80);
    app.see(&all[..60]).await;
    assert_eq!(app.web.asked().len(), 50);
    assert_eq!(app.with_picture(&all[..50]), 50);
}

#[tokio::test]
async fn a_broken_server_is_not_asked_for_all_that_is_in_view() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = &app.many(feed, "news.example", 30)[..10];
    for n in 0..10 {
        app.web
            .put(&format!("news.example/{n}.png"), Reply::status(503));
    }
    for _ in 0..2 {
        app.see(&all[..1]).await;
    }
    assert_eq!(app.web.asked().len(), 1, "not again for scrolling back");
    app.see(all).await;
    assert!(app.web.asked().is_empty(), "nor for the others");
    app.wait(SignedDuration::from_mins(61));
    app.web.put("news.example/0.png", photo(1));
    app.see(&all[..1]).await;
    assert_eq!(app.with_picture(&all[..1]), 1);
}

#[tokio::test]
async fn a_pause_of_the_host_holds_for_what_is_in_view() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 23);
    app.pause(feed);
    app.see(&all[..3]).await;
    assert!(app.web.asked().is_empty());
}

#[tokio::test]
async fn without_pictures_in_lists_scrolling_asks_nobody() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = &app.many(feed, "news.example", 30)[..10];
    let off = Settings {
        list_pictures: false,
        ..Settings::default()
    };
    assert!(app.pictures.see(all));
    let work = app.pictures.work_in_view(|| {
        app.store.save_settings(&off).unwrap();
    });
    assert!(work.await.is_ok());
    assert!((1..=3).contains(&app.web.asked().len()), "it stops");
    app.see(all).await;
    assert!(app.web.asked().is_empty());
}

/// The app may give it up, and the background must not wait for ever.
#[tokio::test]
async fn a_view_that_was_given_up_holds_nobody_back() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 25);
    app.web.state().delay = Duration::from_millis(100);
    assert!(app.pictures.see(&all[..5]));
    let given_up = tokio::time::timeout(A_MOMENT, app.pictures.work_in_view(|| ()));
    assert!(given_up.await.is_err());
    app.work().await;
    assert_eq!(app.with_picture(&all[5..]), 20);
}

/// Other cards of the same silent host wait meanwhile, as in the list of one feed.
#[tokio::test]
async fn a_silent_host_delays_neither_the_next_screen_nor_the_background() {
    let app = App::new().await;
    let silent = app.follow_with_icon("silent.example").await;
    let next = app.follow_with_icon("next.example").await;
    let silent = app.many(silent, "silent.example", 25);
    for n in 0..25 {
        let picture = format!("silent.example/{n}.png");
        app.web.put(&picture, photo(n).held());
    }
    let next = app.many(next, "next.example", 25);
    let scrolls = async {
        app.web.until_asked("silent.example", 1).await;
        // Its 20 newest, while four cards in view still wait.
        app.web.until_asked("next.example", 20).await;
        assert!(!app.pictures.see(&next[..3]), "one runs");
        app.web.until_asked("next.example", 23).await;
        let start = Instant::now();
        while app.with_picture(&next) < 23 {
            assert!(start.elapsed() < Duration::from_secs(10), "they are stored");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(app.web.count("silent.example") <= 2);
        app.web.release();
    };
    tokio::join!(app.see(&silent[..5]), app.work(), scrolls);
    assert_eq!(app.with_picture(&silent[1..5]), 0, "forgotten");
}

/// Each rest is a run of its own, so the run cannot remember it.
#[tokio::test]
async fn a_host_that_has_too_much_to_do_is_left_alone_by_the_view_for_15_minutes() {
    for status in [429, 500, 503] {
        let app = App::new().await;
        let feed = app.follow_with_icon("news.example").await;
        let all = app.many(feed, "news.example", 30);
        for n in 0..10 {
            let picture = format!("news.example/{n}.png");
            app.web.put(&picture, Reply::status(status));
        }
        for n in 0..10 {
            app.see(&all[n..=n]).await;
        }
        assert_eq!(app.web.asked().len(), 1, "{status}");
        app.wait(SignedDuration::from_mins(14));
        app.see(&all[9..10]).await;
        assert!(app.web.asked().is_empty(), "{status}");
        app.work().await;
        assert_eq!(
            app.web.asked().len(),
            20,
            "the background has its own rules"
        );
        app.wait(SignedDuration::from_mins(2));
        app.see(&all[9..10]).await;
        assert_eq!(app.web.asked().len(), 1, "{status}");
    }
}

/// The host that sent the request on is asked first the next time.
#[tokio::test]
async fn whoever_leads_to_such_a_host_is_left_alone_too() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 22);
    for n in 0..2 {
        let to = Reply::to("http://busy.example/a.png");
        app.web.put(&format!("news.example/{n}.png"), to);
    }
    app.web.put("busy.example/a.png", Reply::status(503));
    for n in 0..2 {
        app.see(&all[n..=n]).await;
    }
    assert_eq!(app.web.count("busy.example"), 1);
}

/// A page is there, and its picture would be next.
#[tokio::test]
async fn the_switch_and_a_feed_that_is_left_stop_the_next_request_of_a_job() {
    for in_view in [true, false] {
        for leaves in [true, false] {
            let app = App::new().await;
            let feed = app.follow_with_icon("news.example").await;
            let page = Reply::page("<meta property=og:image content=/1.png>");
            app.web.put("news.example/1", page.held());
            app.web.put("news.example/1.png", photo(1));
            let one = app.article(feed, "http://news.example/1", None);
            if in_view {
                app.bury(feed, "news.example");
            }
            let stops = async {
                app.web.until_asked("news.example/1", 1).await;
                if leaves {
                    app.store.remove_feed(feed).unwrap();
                } else {
                    let off = Settings {
                        list_pictures: false,
                        ..Settings::default()
                    };
                    app.store.save_settings(&off).unwrap();
                }
                app.web.release();
            };
            if in_view {
                let cards = [one];
                tokio::join!(app.see(&cards), stops);
            } else {
                tokio::join!(app.work(), stops);
            }
            assert_eq!(app.web.asked(), ["news.example/1"], "{in_view} {leaves}");
        }
    }
}

#[tokio::test]
async fn the_same_screen_gets_its_pictures_when_it_is_told_again_after_being_offline() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let all = app.many(feed, "news.example", 25);
    app.web.state().is_offline = true;
    app.see(&all[..5]).await;
    assert_eq!(app.with_picture(&all), 0);
    app.web.state().is_offline = false;
    app.see(&all[..5]).await;
    assert_eq!(app.with_picture(&all), 5);
}

impl App {
    /// An article of `bad{n}.example`, whose picture on `cdn.example` gives this status.
    fn bad_on_cdn(&self, feed: Uuid, n: usize, status: u16) -> Uuid {
        let (link, picture) = (
            format!("bad{n}.example/1"),
            format!("cdn.example/bad{n}.png"),
        );
        self.pictured(feed, &link, &picture, Reply::status(status))
    }

    /// Ten old articles with good pictures on `cdn.example`.
    fn good_on_cdn(&self, feed: Uuid) -> Vec<Uuid> {
        let one = |n| {
            let (link, picture) = (format!("good.example/{n}"), format!("cdn.example/{n}.png"));
            self.pictured(feed, &link, &picture, photo(n))
        };
        let good = (0..10).map(one).collect();
        self.bury(feed, "good.example");
        good
    }
}

/// Feeds whose pictures all are on `cdn.example`, which breaks with this status for all of the `bad` ones.
struct Shared {
    app: App,
    /// An old article of each.
    bad: Vec<Uuid>,
    /// Old articles of another feed.
    good: Vec<Uuid>,
}

impl Shared {
    async fn new(bad: usize, status: u16) -> Shared {
        let app = App::new().await;
        let feeds = app.follow_all("bad", bad).await;
        let other = app.follow_with_icon("good.example").await;
        let bad = (0..).zip(feeds).map(|(n, feed)| {
            let old = app.bad_on_cdn(feed, n, status);
            app.bury(feed, &format!("bad{n}.example"));
            old
        });
        let bad = bad.collect();
        let good = app.good_on_cdn(other);
        app.web.asked();
        Shared { app, bad, good }
    }
}

/// Many feeds have their pictures on one CDN.
#[tokio::test]
async fn one_bad_picture_on_a_shared_host_costs_another_feed_nothing_in_view() {
    for status in [500, 502, 503] {
        let Shared { app, bad, good } = Shared::new(1, status).await;
        app.see(&bad).await;
        app.see(&good).await;
        assert_eq!(app.with_picture(&good), 10, "{status}");
    }
}

#[tokio::test]
async fn one_hostile_feed_cannot_close_a_shared_host_for_the_view() {
    let app = App::new().await;
    let evil = app.follow_with_icon("evil.example").await;
    let feed = app.follow_with_icon("good.example").await;
    let bad: Vec<_> = (0..10)
        .map(|n| {
            let (link, picture) = (
                format!("evil.example/{n}"),
                format!("cdn.example/bad{n}.png"),
            );
            app.pictured(evil, &link, &picture, Reply::status(503))
        })
        .collect();
    app.bury(evil, "evil.example");
    let good = app.good_on_cdn(feed);
    for n in 0..5 {
        app.see(&bad[n..=n]).await;
        app.see(&bad[n + 5..n + 6]).await;
        assert_eq!(
            app.web.count("cdn.example/bad"),
            n + 1,
            "once in 15 minutes"
        );
        app.see(&good[n..=n]).await;
        assert_eq!(app.with_picture(&good), n + 1);
        app.wait(SignedDuration::from_mins(16));
    }
}

#[tokio::test]
async fn a_host_that_breaks_for_three_feeds_is_closed_for_all_in_view_and_opens_again() {
    let Shared { app, bad, good } = Shared::new(3, 502).await;
    for one in 0..3 {
        app.see(&bad[one..=one]).await;
    }
    app.web.asked();
    app.see(&good[..2]).await;
    app.wait(SignedDuration::from_mins(14));
    app.see(&good[..2]).await;
    assert!(app.web.asked().is_empty());
    app.wait(SignedDuration::from_mins(2));
    app.see(&good[..2]).await;
    assert_eq!(app.with_picture(&good), 2);
}

/// As in a run: they have to be in a row.
#[tokio::test]
async fn an_answer_in_between_keeps_a_shared_host_open_for_the_view() {
    let Shared { app, bad, good } = Shared::new(4, 500).await;
    app.see(&bad[..1]).await;
    app.see(&bad[1..2]).await;
    app.see(&good[..1]).await;
    app.see(&bad[2..3]).await;
    app.see(&bad[3..]).await;
    app.see(&good[1..3]).await;
    assert_eq!(app.with_picture(&good), 3);
}

#[tokio::test]
async fn what_the_background_hears_closes_a_shared_host_by_the_same_rule() {
    for (count, status, expected) in [(1, 503, 10), (2, 500, 10), (3, 503, 0), (1, 429, 0)] {
        let app = App::new().await;
        let feeds = app.follow_all("bad", count).await;
        let other = app.follow_with_icon("good.example").await;
        for (n, feed) in feeds.into_iter().enumerate() {
            app.bad_on_cdn(feed, n, status);
        }
        app.work().await;
        let good = app.good_on_cdn(other);
        app.see(&good).await;
        assert_eq!(app.with_picture(&good), expected, "{count} {status}");
    }
}

#[tokio::test]
async fn too_many_requests_close_a_shared_host_for_all_in_view() {
    let Shared { app, bad, good } = Shared::new(1, 429).await;
    app.see(&bad).await;
    app.see(&good).await;
    assert_eq!(app.web.asked(), ["cdn.example/bad0.png"]);
    app.wait(SignedDuration::from_mins(16));
    app.see(&good).await;
    assert_eq!(app.with_picture(&good), 10);
}

/// The host in the middle did not say it, and many feeds may use it.
#[tokio::test]
async fn a_shared_host_that_leads_to_a_hostile_one_stays_open_for_other_feeds() {
    let Shared { app, bad, good } = Shared::new(1, 429).await;
    let to_evil = Reply::to("http://evil.example/a.png");
    app.web.put("cdn.example/bad0.png", to_evil);
    app.web.put("evil.example/a.png", Reply::status(429));
    // Together, in one run, and once more in another.
    app.see(&[&bad[..], &good[..5]].concat()).await;
    assert_eq!(app.web.count("evil.example"), 1);
    assert_eq!(app.with_picture(&good), 5);
    app.see(&good).await;
    assert_eq!(app.with_picture(&good), 10);
}

/// From then on the background loads it, and its site must not learn that the user looks at it.
#[tokio::test]
async fn an_article_that_is_saved_meanwhile_is_asked_no_more_in_view() {
    let app = App::new().await;
    let feed = app.follow_with_icon("news.example").await;
    let page = Reply::page("<meta property=og:image content=/page.png>");
    app.web.put("news.example/page", page.held());
    app.web.put("news.example/page.png", photo(1));
    let with_page = app.article(feed, "http://news.example/page", None);
    // It waits for the page, because it is on the same host.
    let waits = app.pictured(feed, "news.example/2", "news.example/2.png", photo(2));
    let other = app.pictured(feed, "news.example/3", "news.example/3.png", photo(3));
    app.bury(feed, "news.example");
    let saves = async {
        app.web.until_asked("news.example/page", 1).await;
        app.store.set_saved(with_page, true).unwrap();
        app.store.set_saved(waits, true).unwrap();
        app.web.release();
    };
    let cards = [with_page, waits, other];
    tokio::join!(app.see(&cards), saves);
    assert_eq!(app.web.asked(), ["news.example/page", "news.example/3.png"]);
}

/// The site may only have lost this file.
#[tokio::test]
async fn a_broken_icon_costs_the_pictures_in_view_nothing() {
    let app = App::new().await;
    let feed = app.follow("news.example");
    app.serve_two_icons(Reply::status(500));
    app.work().await;
    let all = app.many(feed, "news.example", 25);
    app.see(&all[..5]).await;
    assert_eq!(app.with_picture(&all), 5);
}
