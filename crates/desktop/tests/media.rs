//! Sound that plays in a real window, which nobody sees, and what the player must not do. On macOS only,
//! and on the main thread: see `Cargo.toml`. All files are silent, and muted.

mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    common::run_on_main_thread("the_player_plays_what_it_may", player);
}

#[cfg(target_os = "macos")]
fn player() {
    use std::{process, thread};

    let setup = macos::Setup::new();
    let mut context = feedstone_desktop::context();
    let config = context.config_mut();
    config.app.windows[0].visible = false;
    // A site of its own, so that it does not matter who uses the address of Vite.
    config.build.dev_url = Some(setup.site.uri().parse().unwrap());
    let builder = tauri::Builder::default()
        .register_uri_scheme_protocol(macos::UNCHECKED, |_, request| {
            macos::unchecked(request.uri().path(), request.headers())
        });
    let mut app = feedstone_desktop::build_as(builder, setup.options(), context).unwrap();
    // No icon in the Dock, and the keyboard stays with whoever uses this computer.
    app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
    let handle = app.handle().clone();
    thread::spawn(move || {
        let result = thread::spawn(move || setup.try_all(&handle)).join();
        // The app would run for good.
        process::exit(i32::from(result.is_err()));
    });
    app.run(|_, _| {});
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        collections::HashSet,
        net::{SocketAddr, TcpListener},
        sync::{
            Arc, OnceLock,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        thread,
        time::{Duration, Instant},
    };

    use base64::{Engine, engine::general_purpose::STANDARD};
    use feedstone_core::{
        blocks::{Block, BlockKind},
        extract::metadata::Metadata,
        fetch::Fetcher,
        sources::Audio,
        store::{NewItem, Saved, Store},
    };
    use feedstone_desktop::Options;
    use serde_json::{Value, json};
    use tauri::{
        AppHandle, Manager, WebviewWindow,
        http::{HeaderMap, Response},
    };
    use url::Url;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::any};

    use super::common::{self, Folder, html, new_server, read, until, wait};

    const SECONDS: usize = 30;

    /// Serves the hostile files as they are, to see whether the player would follow them. Only this test
    /// has it.
    pub const UNCHECKED: &str = "unchecked";

    /// The page where the CSP allows other sources too.
    const ALLOWED: &str = "/allowed";

    /// The hostile files. They name addresses at the site that must never be asked.
    static HOSTILE: OnceLock<Vec<Hostile>> = OnceLock::new();

    struct Hostile {
        name: &'static str,
        /// What core would call it.
        mime: &'static str,
        /// The start. All after it is zeros.
        bytes: Vec<u8>,
        length: usize,
    }

    /// The name of a movie at `UNCHECKED` that names no other file.
    const HARMLESS: &str = "harmless";

    /// The longest answer without our check, as with it.
    const MOST: usize = 1 << 20;

    pub struct Setup {
        folder: Folder,
        /// The page of the window.
        pub site: MockServer,
        /// Where the feed has its files.
        files: MockServer,
        /// What the hostile files name.
        named: MockServer,
        tls: Tls,
        article: String,
    }

    impl Setup {
        pub fn new() -> Setup {
            let csp = &read("tauri.conf.json")["app"]["security"]["devCsp"];
            let csp = csp.as_str().unwrap();
            assert!(csp.contains("media-src feedstone-media:"));
            let page = |sources: &str| {
                let csp = csp.replace("media-src ", &format!("media-src {sources} "));
                html("<!doctype html>").insert_header("content-security-policy", csp)
            };
            let app = page(&format!("{UNCHECKED}:"));
            let allowed = page("http: https: data: blob:");
            let site = serve(move |request: &Request| match request.url.path() {
                ALLOWED => allowed.clone(),
                _ => app.clone(),
            });

            let named = serve(|request: &Request| part_of(&silence(SECONDS), &request.headers));
            let uri = named.uri();
            HOSTILE.get_or_init(|| {
                let whole = |name, mime, bytes: Vec<u8>| Hostile {
                    name,
                    mime,
                    length: bytes.len(),
                    bytes,
                };
                let playlist = format!("#EXTM3U\n{uri}/playlist\n");
                let mut files = vec![
                    whole(
                        "reference",
                        "video/mp4",
                        reference_movie(&format!("{uri}/reference")),
                    ),
                    whole(
                        "dref",
                        "video/mp4",
                        mp4(&entry(0, &format!("{uri}/dref\0"))),
                    ),
                    whole("playlist", "audio/mpeg", playlist.into_bytes()),
                ];
                // The size of the first box of a movie can be the start of sound.
                files.extend(
                    [
                        ("id3", "audio/mpeg", *b"ID3\x03"),
                        ("mp3", "audio/mpeg", *b"\xff\xfb\x90\0"),
                        ("aac", "audio/aac", *b"\xff\xf1\x50\x80"),
                        ("flac", "audio/flac", *b"fLaC"),
                        ("ogg", "audio/ogg", *b"OggS"),
                    ]
                    .map(|(name, mime, size)| {
                        let movie = names_a_movie(&format!("{uri}/{name}"));
                        Hostile {
                            name,
                            mime,
                            bytes: [&size, &b"moov"[..], &movie].concat(),
                            length: u32::from_be_bytes(size) as usize,
                        }
                    }),
                );
                files
            });
            let files = serve(
                |request: &Request| match hostile(&request.url.path()[1..]) {
                    Some(file) => part(&file.bytes, file.length, &request.headers),
                    None => part_of(&silence(SECONDS), &request.headers),
                },
            );

            let folder = Folder::new();
            let article = save(&folder, &files);
            Setup {
                folder,
                site,
                files,
                named,
                tls: Tls::new(),
                article,
            }
        }

        pub fn options(&self) -> Options {
            let place = ("127.0.0.1".into(), self.files.address().port());
            Options {
                fetcher: Fetcher::new(HashSet::from([place])),
                ..common::options(&self.folder.0)
            }
        }

        pub fn try_all(self, app: &AppHandle) {
            until("the window opens", || {
                app.get_webview_window("main").is_some()
            });
            let window = app.get_webview_window("main").unwrap();
            assert!(!window.is_visible().unwrap());
            let page = Page(window);
            let home = json!(format!("complete{}", self.site.uri()));
            until("the page is there", || {
                page.try_ask("document.readyState + location.origin", 5) == Some(home.clone())
            });
            self.an_episode_plays_and_seeks(&page);
            self.a_file_cannot_make_the_player_fetch(&page);
            self.a_new_page_ends_the_old_loads(&page);
            // The last one, because it leaves the page.
            self.only_our_address_plays(&page);
        }

        fn view(&self, page: &Page) -> Value {
            let id = json!({ "id": self.article, "asked": false });
            page.call("open_article", &id)
        }

        /// The address of a file, for a new load.
        fn address(&self, page: &Page, item: &str, hash: &Value) -> String {
            let load = page.call("next_media_load", &json!({}));
            let hash = hash.as_str().unwrap();
            format!(
                "feedstone-media://localhost/{load}/{}/{item}/{hash}",
                self.article
            )
        }

        /// The same for the episode.
        fn episode(&self, page: &Page) -> String {
            let view = self.view(page);
            self.address(page, "episode", &view["episode"]["hash"])
        }

        fn an_episode_plays_and_seeks(&self, page: &Page) {
            page.open(&self.episode(page));
            page.until("the length is known", "player.readyState >= 1");
            let length = page.ask("player.duration").as_f64().unwrap();
            assert!((length - SECONDS as f64).abs() < 0.5, "{length}");

            let mut said = page.jumps_to(length * 0.9);

            page.ask("player.play().catch((error) => { player.failure = String(error) }); 0");
            let plays = page.watch(&mut said, |state| {
                seconds(state) > 27.5 || !state["failure"].is_null()
            });
            assert!(
                plays && page.ask("player.failure ?? null").is_null(),
                "it does not play: {}",
                page.report(&said)
            );
            page.ask("player.pause(); 0");
            println!("test an_episode_plays_and_seeks ... ok");
        }

        fn a_new_page_ends_the_old_loads(&self, page: &Page) {
            let address = self.episode(page);
            page.open(&address);
            page.until("it is open", "player.readyState >= 1");
            // Given out, but not used.
            let unused = self.episode(page);
            page.go_to("/new");
            for old in [address, unused] {
                page.open(&old);
                page.until("the old load is refused", "player.error !== null");
            }
            page.open(&self.episode(page));
            page.until("a new load works", "player.readyState >= 1");
            println!("test a_new_page_ends_the_old_loads ... ok");
        }

        /// Every other source is tried with a real file of sound: first under the CSP of the app, and then
        /// under one that allows it, or an error would prove nothing. Looks at all of them before it fails.
        fn only_our_address_plays(&self, page: &Page) {
            let direct = json!(format!("{}/direct", self.files.uri())).to_string();
            let https = json!(format!("https://{}/a.wav", self.tls.address)).to_string();
            let data = "'data:audio/wav;base64,' + file".to_owned();
            let blob = "URL.createObjectURL(new Blob([Uint8Array.from(atob(file), \
                (c) => c.charCodeAt(0))], { type: 'audio/wav' }))";
            let sources = [
                ("http", direct),
                ("https", https),
                ("data", data),
                ("blob", blob.to_owned()),
            ];
            let asked = || {
                let requests = wait(self.files.received_requests()).unwrap();
                let direct = requests.iter().filter(|r| r.url.path() == "/direct");
                (direct.count(), self.tls.connections.load(Ordering::SeqCst))
            };
            let mut wrong = vec![];
            for (place, is_allowed) in [("/again", false), (ALLOWED, true)] {
                page.go_to(place);
                page.ask(&format!(
                    "{WATCH} globalThis.file = '{}'; 0",
                    STANDARD.encode(silence(1))
                ));
                for (name, source) in &sources {
                    let before = asked();
                    page.ask(&format!("tried = '{name}'; 0"));
                    page.open_script(source);
                    let found = page.what_happens();
                    let is_asked = asked() != before;
                    println!("{name}, allowed: {is_allowed}, server asked: {is_asked}, {found}");
                    // As it should be for a source that is stopped, and for one that plays.
                    let is_silent = found["length"] == "NaN" && found["time"] == 0.0;
                    let plays = found["time"].as_f64() > Some(0.0);
                    let is_right = match (is_allowed, *name) {
                        (false, _) => is_silent && !is_asked,
                        (true, "http") => plays && is_asked,
                        // Nobody has a certificate for this one.
                        (true, "https") => is_asked,
                        (true, _) => plays,
                    };
                    if !is_right {
                        wrong.push(format!("{name}, allowed: {is_allowed}"));
                    }
                }
            }
            page.ask("player.remove(); 0");
            assert!(wrong.is_empty(), "{wrong:?}");
            println!("test only_our_address_plays ... ok");
        }

        fn a_file_cannot_make_the_player_fetch(&self, page: &Page) {
            let asked = || wait(self.named.received_requests()).unwrap();
            let view = self.view(page);
            for (number, file) in HOSTILE.get().unwrap().iter().enumerate() {
                let name = file.name;
                let hash = &view["media"][number];
                page.open(&self.address(page, &number.to_string(), hash));
                page.until("it is refused", "player.error !== null");
                let why = json!({
                    "articleId": self.article, "item": number.to_string(), "hash": hash,
                });
                assert_eq!(page.call("media_problem", &why), "not_media", "{name}");
                assert!(asked().is_empty(), "{name}");
            }
            println!("test a_file_cannot_make_the_player_fetch ... ok");

            // Not a test: it tells whether the player of this system would follow them without our check.
            // The harmless movie shows that files arrive this way at all.
            page.open(&format!("{UNCHECKED}://localhost/{HARMLESS}"));
            page.wait_for("player.error !== null || player.readyState >= 1");
            let is_played = page.is("player.readyState >= 1");
            println!("without the check, the harmless movie is played: {is_played}");
            for Hostile { name, .. } in HOSTILE.get().unwrap() {
                let before = asked().len();
                page.open(&format!("{UNCHECKED}://localhost/{name}"));
                page.ask("player.play().catch(() => {}); 0");
                thread::sleep(Duration::from_secs(3));
                let is_followed = asked().len() > before;
                let state = page.ask("[player.readyState, player.error?.code ?? null]");
                println!("without the check, the player follows {name}: {is_followed}, {state}");
            }
            page.ask("player.remove(); 0");
        }
    }

    /// Accepts connections for https, and ends each at once.
    struct Tls {
        address: SocketAddr,
        connections: Arc<AtomicUsize>,
    }

    impl Tls {
        fn new() -> Tls {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let connections = Arc::new(AtomicUsize::new(0));
            let count = connections.clone();
            thread::spawn(move || {
                for _ in listener.incoming() {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            });
            Tls {
                address,
                connections,
            }
        }
    }

    /// Notes what the CSP stops, but only of the kind that is tried: an event can come late. For `data:`
    /// and `blob:` the event may have nothing else than the scheme.
    const WATCH: &str = "globalThis.stopped = [];
        globalThis.tried = '';
        document.addEventListener('securitypolicyviolation', (event) => {
            if (event.blockedURI.split(':')[0] === tried) {
                stopped.push([event.effectiveDirective, event.blockedURI.slice(0, 60)]);
            }
        });";

    /// What became of the source of the player.
    const FOUND: &str = "({
        stopped,
        error: player.error && [player.error.code, player.error.message],
        networkState: player.networkState,
        readyState: player.readyState,
        length: String(player.duration),
        time: player.currentTime,
        play: player.failure ?? null,
    })";

    /// Where the player says it is.
    const PLACE: &str = "({
        seeking: player.seeking,
        readyState: player.readyState,
        currentTime: player.currentTime,
        seekable: Array.from(player.seekable, (_, i) => [player.seekable.start(i), player.seekable.end(i)]),
        duration: String(player.duration),
        failure: player.failure ?? null,
    })";

    fn seconds(state: &Value) -> f64 {
        state["currentTime"].as_f64().unwrap_or(f64::NAN)
    }

    /// What the player said at `PLACE` since a jump, and after how much time.
    struct Said {
        start: Instant,
        states: Vec<(Duration, Value)>,
    }

    impl Said {
        /// Leaves out what only says that it plays on.
        fn note(&mut self, state: Value) {
            let is_new = self.states.last().is_none_or(|(_, last)| {
                let mut same = last.clone();
                same["currentTime"] = state["currentTime"].clone();
                same != state || (seconds(last) - seconds(&state)).abs() >= 0.5
            });
            if is_new {
                self.states.push((self.start.elapsed(), state));
            }
        }
    }

    /// Notes the events of a jump: one that the player drops at once has none.
    const WATCH_JUMP: &str = "globalThis.jumpEvents = [];
        for (const name of ['seeking', 'seeked', 'timeupdate', 'canplay', 'waiting']) {
            player.addEventListener(name, () => jumpEvents.push([name, player.currentTime]));
        }";

    struct Page(WebviewWindow);

    impl Page {
        /// What a script in the page gives. It must give something: null is an answer too.
        fn ask(&self, script: &str) -> Value {
            let answer = self.try_ask(script, 30);
            answer.unwrap_or_else(|| panic!("the page gave no answer to: {script:.300}"))
        }

        /// `None` when no answer comes in time, or the script failed.
        fn try_ask(&self, script: &str, seconds: u64) -> Option<Value> {
            let (send, answer) = mpsc::channel();
            let send = move |json| drop(send.send(json));
            self.0.eval_with_callback(script, send).unwrap();
            let answer = answer.recv_timeout(Duration::from_secs(seconds)).ok()?;
            serde_json::from_str(&answer).ok()
        }

        /// Not so when there is no answer, as while another page is loaded.
        fn is(&self, script: &str) -> bool {
            !matches!(
                self.try_ask(script, 5),
                None | Some(Value::Null | Value::Bool(false))
            )
        }

        /// Loads another page of the site.
        fn go_to(&self, place: &str) {
            // The old page may be gone before it answers.
            self.try_ask(&format!("location.href = '{place}'; 0"), 1);
            self.until(
                "the page is there",
                &format!("document.readyState === 'complete' && location.pathname === '{place}'"),
            );
        }

        fn until(&self, what: &str, script: &str) {
            until(what, || self.is(script));
        }

        /// Waits until this is so, but only for some time: it may never be.
        fn wait_for(&self, script: &str) {
            let start = Instant::now();
            while !self.is(script) && start.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(20));
            }
        }

        /// Waits until the player is at the second that it is told to jump to. It once said 0 without seeking.
        /// So this prints when it is elsewhere for a moment, and fails with all that it said when it stays there.
        fn jumps_to(&self, second: f64) -> Said {
            let mut said = Said {
                start: Instant::now(),
                states: vec![],
            };
            said.note(self.ask(&format!(
                "{WATCH_JUMP}
                 globalThis.before = {PLACE};
                 player.currentTime = {second};
                 before"
            )));
            let mut was_elsewhere = false;
            let has_arrived = self.watch(&mut said, |state| {
                let is_seeking = state["seeking"] == true;
                let is_there = (seconds(state) - second).abs() < 0.5;
                was_elsewhere |= !is_seeking && !is_there;
                !is_seeking && is_there && state["readyState"].as_u64() >= Some(2)
            });
            let report = || format!("jump to {second}, {}", self.report(&said));
            assert!(has_arrived, "the jump was lost: {}", report());
            if was_elsewhere {
                println!(
                    "the jump arrived, but the player was elsewhere before: {}",
                    report()
                );
            }
            said
        }

        /// Notes what the player says until this is so. Gives false when it never is.
        fn watch(&self, said: &mut Said, mut is_so: impl FnMut(&Value) -> bool) -> bool {
            let start = Instant::now();
            loop {
                let state = self.ask(PLACE);
                let is_over = is_so(&state);
                said.note(state);
                if is_over || start.elapsed() > Duration::from_secs(20) {
                    return is_over;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }

        fn report(&self, said: &Said) -> String {
            let events = self.ask("jumpEvents");
            let states = said.states.iter();
            let states: String = states
                .map(|(after, state)| format!("\n  {} ms: {state}", after.as_millis()))
                .collect();
            format!("events: {events}, the player said:{states}")
        }

        /// Tries to play the source that the player just got. In a hidden window events can come some
        /// seconds late.
        fn what_happens(&self) -> Value {
            self.wait_for("player.error !== null || player.readyState >= 1");
            self.ask("player.play().catch((error) => { player.failure = String(error) }); 0");
            self.wait_for(
                "player.currentTime > 0 || (player.error !== null && stopped.length > 0)",
            );
            self.ask(FOUND)
        }

        /// Calls a command as the UI does.
        fn call(&self, command: &str, args: &Value) -> Value {
            self.ask(&format!(
                "globalThis.answer = null;
                 __TAURI_INTERNALS__.invoke('{command}', {args})
                     .then((good) => {{ answer = [good] }}, (bad) => {{ answer = ['failed', bad] }});
                 0"
            ));
            self.until(command, "answer !== null");
            let answer = self.ask("answer");
            assert_eq!(answer.as_array().unwrap().len(), 1, "{answer}");
            answer[0].clone()
        }

        fn open(&self, address: &str) {
            self.open_script(&json!(address).to_string());
        }

        /// Gives a new player this source, which is an expression. It makes no sound.
        fn open_script(&self, source: &str) {
            self.ask(&format!(
                "globalThis.player?.remove();
                 globalThis.stopped = [];
                 globalThis.player = document.createElement('audio');
                 player.muted = true;
                 player.preload = 'auto';
                 document.body.append(player);
                 player.src = {source};
                 player.load(); 0"
            ));
        }
    }

    fn serve(answer: impl Fn(&Request) -> ResponseTemplate + Send + Sync + 'static) -> MockServer {
        let server = new_server();
        wait(Mock::given(any()).respond_with(answer).mount(&server));
        server
    }

    /// An article with a silent episode, and a block for each hostile file.
    fn save(folder: &Folder, files: &MockServer) -> String {
        let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
        // Not allowed, so nothing is asked.
        let feed = "http://127.0.0.1:1/feed".parse().unwrap();
        let url = |name: &str| -> Url { format!("{}/{name}", files.uri()).parse().unwrap() };
        let blocks = HOSTILE.get().unwrap().iter().map(|file| Block {
            id: 0,
            kind: BlockKind::Audio {
                src: url(file.name),
            },
        });
        let item = NewItem {
            feed_id: store.add_feed(&feed, "A", None).unwrap(),
            item_key: "a".into(),
            link: None,
            metadata: Metadata::default(),
            tags: vec![],
            blocks: blocks.collect(),
            text: "Notes".into(),
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: Some(Audio {
                url: url("silence"),
                seconds: None,
            }),
            origin: None,
        };
        match store.save_item(item).unwrap() {
            Saved::Created(id) => id.to_string(),
            _ => panic!("expected a new article"),
        }
    }

    fn hostile(name: &str) -> Option<&'static Hostile> {
        let mut files = HOSTILE.get().unwrap().iter();
        files.find(|file| file.name == name)
    }

    /// The part of a file that a request asks for, or all of it, but at most this many bytes, and its
    /// `Content-Range`. After `bytes` the file has zeros.
    fn cut(bytes: &[u8], length: usize, headers: &HeaderMap, most: usize) -> (String, Vec<u8>) {
        let last = length - 1;
        let range = headers.get("range").and_then(|range| {
            let range = range.to_str().ok()?.strip_prefix("bytes=")?;
            let (start, end) = range.split_once('-')?;
            Some((start.parse().ok()?, end.parse().unwrap_or(last)))
        });
        let (start, end) = range.unwrap_or((0, last));
        let start = last.min(start);
        let end = last.min(end).min(start + most - 1);
        let mut part = bytes[bytes.len().min(start)..bytes.len().min(end + 1)].to_vec();
        part.resize(end + 1 - start, 0);
        (format!("bytes {start}-{end}/{length}"), part)
    }

    fn part_of(bytes: &[u8], headers: &HeaderMap) -> ResponseTemplate {
        part(bytes, bytes.len(), headers)
    }

    fn part(bytes: &[u8], length: usize, headers: &HeaderMap) -> ResponseTemplate {
        // Only core asks for the long ones, and it says how much.
        let (range, part) = cut(bytes, length, headers, length);
        ResponseTemplate::new(206)
            .insert_header("content-range", range)
            .insert_header("accept-ranges", "bytes")
            .set_body_raw(part, "audio/mpeg")
    }

    pub fn unchecked(path: &str, headers: &HeaderMap) -> Response<Vec<u8>> {
        let (bytes, length, mime) = match hostile(&path[1..]) {
            Some(file) => (file.bytes.clone(), file.length, file.mime),
            // All its samples are in the file.
            None => (mp4(&entry(1, "")), 100_000, "video/mp4"),
        };
        let (range, part) = cut(&bytes, length, headers, MOST);
        Response::builder()
            .status(206)
            .header("content-type", mime)
            .header("accept-ranges", "bytes")
            .header("content-range", range)
            .body(part)
            .unwrap()
    }

    const RATE: u32 = 44_100;

    /// A WAV file. With `SECONDS` it is larger than what is asked from a server at a time.
    fn silence(seconds: usize) -> Vec<u8> {
        let length = seconds as u32 * RATE * 2;
        let mut file = [&b"RIFF"[..], &(length + 36).to_le_bytes(), b"WAVEfmt "].concat();
        file.extend(16_u32.to_le_bytes());
        // PCM, one channel, 16 bits.
        file.extend([1, 0, 1, 0]);
        file.extend(RATE.to_le_bytes());
        file.extend((RATE * 2).to_le_bytes());
        file.extend([2, 0, 16, 0]);
        file.extend(b"data");
        file.extend(length.to_le_bytes());
        file.resize(file.len() + length as usize, 0);
        file
    }

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u32 + 8).to_be_bytes();
        [&size, &name[..], content].concat()
    }

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    /// Of a `dref`: a file at an address, or this one when `flags` is 1.
    fn entry(flags: u32, address: &str) -> Vec<u8> {
        boxed(b"url ", &[&numbers(&[flags]), address.as_bytes()].concat())
    }

    /// It says that it is an ordinary MP4.
    fn start() -> Vec<u8> {
        boxed(b"ftyp", b"isom\0\0\x02\0isomiso2mp41")
    }

    /// A movie of QuickTime that is only the address of another one.
    fn reference_movie(address: &str) -> Vec<u8> {
        [start(), boxed(b"moov", &names_a_movie(address))].concat()
    }

    /// What such a movie has inside.
    fn names_a_movie(address: &str) -> Vec<u8> {
        let address = [address.as_bytes(), b"\0"].concat();
        let length = numbers(&[address.len() as u32]);
        let place = [&[0; 4], &b"url "[..], &length, &address].concat();
        boxed(b"rmra", &boxed(b"rmda", &boxed(b"rdrf", &place)))
    }

    /// One second of silence, whose bytes are where the entry says.
    fn mp4(entry: &[u8]) -> Vec<u8> {
        let one = 0x0001_0000;
        let matrix = numbers(&[one, 0, 0, 0, one, 0, 0, 0, 0x4000_0000]);
        let header = [
            numbers(&[0, 0, 0, RATE, RATE, one, 0x0100_0000, 0, 0]),
            matrix.clone(),
        ];
        let header = [header.concat(), vec![0; 24], numbers(&[2])].concat();
        let track = numbers(&[7, 0, 0, 1, 0, RATE, 0, 0, 0, 0x0100_0000]);
        let track = [track, matrix, vec![0; 8]].concat();
        let sound = [&[0; 6][..], &[0, 1], &[0; 8], &[0, 1, 0, 16], &[0; 4]].concat();
        let sound = [sound, numbers(&[RATE << 16])].concat();
        let samples = [
            boxed(
                b"stsd",
                &[numbers(&[0, 1]), boxed(b"twos", &sound)].concat(),
            ),
            boxed(b"stts", &numbers(&[0, 1, RATE, 1])),
            boxed(b"stsc", &numbers(&[0, 1, 1, RATE, 1])),
            boxed(b"stsz", &numbers(&[0, 2, RATE])),
            // After the header of the silent WAV.
            boxed(b"stco", &numbers(&[0, 1, 44])),
        ];
        let files = boxed(b"dref", &[&numbers(&[0, 1]), entry].concat());
        let media = [
            boxed(b"smhd", &[0; 8]),
            boxed(b"dinf", &files),
            boxed(b"stbl", &samples.concat()),
        ];
        let track_media = [
            boxed(b"mdhd", &numbers(&[0, 0, 0, RATE, RATE, 0x55c4_0000])),
            boxed(b"hdlr", &[&[0; 8], &b"soun"[..], &[0; 13]].concat()),
            boxed(b"minf", &media.concat()),
        ];
        let track = [
            boxed(b"tkhd", &track),
            boxed(b"mdia", &track_media.concat()),
        ];
        let movie = [boxed(b"mvhd", &header), boxed(b"trak", &track.concat())];
        [start(), boxed(b"moov", &movie.concat())].concat()
    }
}
