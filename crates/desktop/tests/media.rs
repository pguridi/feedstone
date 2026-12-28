//! Sound that plays in a real window, which nobody sees, and what the player must not do. On macOS only,
//! and on the main thread: see `Cargo.toml`. All files are silent, and muted.

mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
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
        sync::{OnceLock, mpsc},
        time::Duration,
    };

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

    /// The hostile files. They name addresses at the site that must never be asked.
    static HOSTILE: OnceLock<Vec<(&str, Vec<u8>)>> = OnceLock::new();

    pub struct Setup {
        folder: Folder,
        /// The page of the window.
        pub site: MockServer,
        /// Where the feed has its files.
        files: MockServer,
        /// What the hostile files name.
        named: MockServer,
        article: String,
    }

    impl Setup {
        pub fn new() -> Setup {
            let csp = &read("tauri.conf.json")["app"]["security"]["devCsp"];
            let csp = csp.as_str().unwrap();
            assert!(csp.contains("media-src feedstone-media:"));
            let ours = format!("media-src {UNCHECKED}: ");
            let csp = csp.replace("media-src ", &ours);
            let page = html("<!doctype html>").insert_header("content-security-policy", csp);
            let site = serve(move |_: &Request| page.clone());

            let named = serve(|request: &Request| part_of(&silence(), &request.headers));
            let uri = named.uri();
            HOSTILE.get_or_init(|| {
                vec![
                    ("reference", reference_movie(&format!("{uri}/reference"))),
                    ("dref", mp4(&entry(0, &format!("{uri}/dref\0")))),
                    (
                        "playlist",
                        format!("#EXTM3U\n{uri}/playlist\n").into_bytes(),
                    ),
                ]
            });
            let files = serve(|request: &Request| {
                let name = &request.url.path()[1..];
                let hostile = HOSTILE.get().unwrap().iter();
                let found = hostile.clone().find(|(hostile, _)| *hostile == name);
                let bytes = found.map_or_else(silence, |(_, bytes)| bytes.clone());
                part_of(&bytes, &request.headers)
            });

            let folder = Folder::new();
            let article = save(&folder, &files);
            Setup {
                folder,
                site,
                files,
                named,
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
            let home = format!("complete{}", self.site.uri());
            until("the page is there", || {
                page.ask("document.readyState + location.origin") == home
            });
            self.an_episode_plays_and_seeks(&page);
            self.only_our_address_plays(&page);
            self.a_file_cannot_make_the_player_fetch(&page);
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

        fn an_episode_plays_and_seeks(&self, page: &Page) {
            let view = self.view(page);
            page.open(&self.address(page, "episode", &view["episode"]["hash"]));
            page.until("the length is known", "player.readyState >= 1");
            let length = page.ask("player.duration").as_f64().unwrap();
            assert!((length - SECONDS as f64).abs() < 0.5, "{length}");

            page.ask("player.currentTime = player.duration * 0.9; 0");
            page.until("it jumps", "!player.seeking && player.readyState >= 2");
            let place = page.ask("player.currentTime").as_f64().unwrap();
            assert!((place - 27.0).abs() < 0.5, "{place}");

            page.ask("player.play().catch((error) => { player.failure = String(error) }); 0");
            page.until("it plays", "player.currentTime > 27.5 || player.failure");
            assert_eq!(page.ask("player.failure ?? null"), json!(null));
            page.ask("player.pause(); 0");
            println!("test an_episode_plays_and_seeks ... ok");
        }

        fn only_our_address_plays(&self, page: &Page) {
            page.ask(
                "globalThis.stopped = 0;
                 document.addEventListener('securitypolicyviolation', () => stopped++); 0",
            );
            let direct = json!(format!("{}/direct", self.files.uri()));
            let https = json!("https://127.0.0.1:9/a.mp3");
            for source in [
                direct.to_string(),
                https.to_string(),
                "'data:audio/wav;base64,UklGRg=='".into(),
                "URL.createObjectURL(new Blob(['RIFF'], { type: 'audio/wav' }))".into(),
            ] {
                page.ask("stopped = 0; 0");
                page.open_script(&source);
                page.until("the CSP stops it", "stopped > 0");
                page.until("it fails", "player.error !== null");
            }
            let asked = wait(self.files.received_requests()).unwrap();
            assert!(asked.iter().all(|request| request.url.path() != "/direct"));
            println!("test only_our_address_plays ... ok");
        }

        fn a_file_cannot_make_the_player_fetch(&self, page: &Page) {
            let asked = || wait(self.named.received_requests()).unwrap();
            let view = self.view(page);
            for (number, (name, _)) in HOSTILE.get().unwrap().iter().enumerate() {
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
            for (name, _) in HOSTILE.get().unwrap() {
                let before = asked().len();
                page.open(&format!("{UNCHECKED}://localhost/{name}"));
                page.ask("player.play().catch(() => {}); 0");
                std::thread::sleep(Duration::from_secs(3));
                let is_followed = asked().len() > before;
                println!("without the check, the player follows {name}: {is_followed}");
            }
            page.ask("player.remove(); 0");
        }
    }

    struct Page(WebviewWindow);

    impl Page {
        /// What a script in the page gives. Null when the page does not answer.
        fn ask(&self, script: &str) -> Value {
            let (send, answer) = mpsc::channel();
            let send = move |json| drop(send.send(json));
            self.0.eval_with_callback(script, send).unwrap();
            let answer = answer.recv_timeout(Duration::from_secs(5));
            serde_json::from_str(&answer.unwrap_or_default()).unwrap_or_default()
        }

        fn until(&self, what: &str, script: &str) {
            until(what, || {
                let answer = self.ask(script);
                !matches!(answer, Value::Null | Value::Bool(false))
            });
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
        let blocks = HOSTILE.get().unwrap().iter().map(|(name, _)| Block {
            id: 0,
            kind: BlockKind::Audio { src: url(name) },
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

    /// The first and the last byte that a request asks for, or all of them.
    fn range(headers: &HeaderMap, total: usize) -> (usize, usize) {
        let range = headers.get("range").and_then(|range| {
            let range = range.to_str().ok()?.strip_prefix("bytes=")?;
            let (start, end) = range.split_once('-')?;
            Some((start.parse().ok()?, end.parse().unwrap_or(total)))
        });
        let (start, end) = range.unwrap_or((0, total));
        (start.min(total - 1), end.min(total - 1))
    }

    fn part_of(bytes: &[u8], headers: &HeaderMap) -> ResponseTemplate {
        let (start, end) = range(headers, bytes.len());
        ResponseTemplate::new(206)
            .insert_header(
                "content-range",
                format!("bytes {start}-{end}/{}", bytes.len()),
            )
            .insert_header("accept-ranges", "bytes")
            .set_body_raw(&bytes[start..=end], "audio/mpeg")
    }

    pub fn unchecked(path: &str, headers: &HeaderMap) -> Response<Vec<u8>> {
        let mut hostile = HOSTILE.get().unwrap().iter();
        let found = hostile.find(|(name, _)| path[1..] == **name);
        let bytes = found.map(|(_, bytes)| &bytes[..]).unwrap_or(b"none");
        let (start, end) = range(headers, bytes.len());
        let kind = if bytes.starts_with(b"#") {
            "audio/mpeg"
        } else {
            "video/mp4"
        };
        Response::builder()
            .status(206)
            .header("content-type", kind)
            .header("accept-ranges", "bytes")
            .header(
                "content-range",
                format!("bytes {start}-{end}/{}", bytes.len()),
            )
            .body(bytes[start..=end].to_vec())
            .unwrap()
    }

    const RATE: u32 = 44_100;

    /// A WAV file, larger than what is asked from a server at a time.
    fn silence() -> Vec<u8> {
        let length = SECONDS as u32 * RATE * 2;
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
        let address = [address.as_bytes(), b"\0"].concat();
        let length = numbers(&[address.len() as u32]);
        let place = [&[0; 4], &b"url "[..], &length, &address].concat();
        let movie = boxed(b"rmra", &boxed(b"rmda", &boxed(b"rdrf", &place)));
        [start(), boxed(b"moov", &movie)].concat()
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
