//! A web for the pictures of the app, which come only from public addresses. Every name leads to a server on
//! this computer, which knows the sites by their names.

use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};

use feedstone_core::fetch::Fetcher;
use image::{ImageFormat, Rgb, RgbImage};

use crate::common::{item, rss};

#[derive(Default)]
struct State {
    /// The type and body, by host and path.
    pages: HashMap<String, (&'static str, Vec<u8>)>,
    /// How often each was asked for.
    asked: HashMap<String, usize>,
    /// Whether nobody can be reached.
    is_offline: bool,
    /// While set, what ends with this waits.
    held: Option<&'static str>,
}

pub struct Web {
    pub address: SocketAddr,
    state: Mutex<State>,
    changed: Condvar,
}

impl Web {
    pub fn new() -> Arc<Web> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let web = Arc::new(Web {
            address: listener.local_addr().unwrap(),
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let serving = web.clone();
        // Both end with the test.
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let web = serving.clone();
                thread::spawn(move || web.answer(stream));
            }
        });
        web
    }

    pub fn fetcher(&self) -> Fetcher {
        fetcher_to(self.address)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn serve(&self, address: &str, mime: &'static str, body: impl Into<Vec<u8>>) {
        let page = (mime, body.into());
        self.state().pages.insert(address.into(), page);
    }

    /// A site with a feed of one article, an icon that no other site has, and a picture.
    pub fn site(&self, number: u32) -> String {
        let host = format!("site{number}.example");
        let article = item(
            &format!("Story {number}"),
            &format!("http://{host}/story"),
            &format!("Words<img src=\"http://{host}/photo.png\">"),
        );
        let site = format!("<link>http://{host}/</link>{article}");
        let feed = rss(&format!("Site {number}"), &site);
        self.serve(&format!("{host}/feed"), "application/rss+xml", feed);
        self.home(number);
        host
    }

    /// Only what the icon and the picture of a site need.
    pub fn home(&self, number: u32) {
        let host = format!("site{number}.example");
        let head = "<link rel=icon sizes=64x64 href=/icon.png>";
        self.serve(&format!("{host}/"), "text/html", head);
        let icon = drawing(64, 64, number);
        self.serve(&format!("{host}/icon.png"), "image/png", icon);
        let photo = drawing(120, 100, number);
        self.serve(&format!("{host}/photo.png"), "image/png", photo);
    }

    /// A picture at this address.
    pub fn photo(&self, address: &str, number: u32) {
        self.serve(address, "image/png", drawing(120, 100, number));
    }

    pub fn set_offline(&self, is_offline: bool) {
        self.state().is_offline = is_offline;
    }

    /// Lets what ends with this wait, until `None`.
    pub fn hold(&self, end: Option<&'static str>) {
        self.state().held = end;
        self.changed.notify_all();
    }

    /// How often addresses with this end were asked for.
    pub fn hits(&self, end: &str) -> usize {
        let state = self.state();
        let asked = state.asked.iter();
        asked
            .filter(|(at, _)| at.ends_with(end))
            .map(|(_, count)| count)
            .sum()
    }

    fn answer(&self, mut stream: TcpStream) -> Option<()> {
        // So that a connection without a request ends too.
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .ok()?;
        let mut request = vec![];
        let mut part = [0; 1024];
        while !request.ends_with(b"\r\n\r\n") {
            match stream.read(&mut part).ok()? {
                0 => return None,
                read => request.extend(&part[..read]),
            }
        }
        let request = String::from_utf8(request).ok()?;
        let path = request.split(' ').nth(1)?;
        let mut lines = request.lines();
        let host = lines.find_map(|line| line.strip_prefix("host: "))?;
        let address = format!("{host}{path}");
        let page = {
            let mut state = self.state();
            if state.is_offline {
                return None;
            }
            *state.asked.entry(address.clone()).or_default() += 1;
            while state.held.is_some_and(|end| address.ends_with(end)) {
                state = self.changed.wait(state).unwrap();
            }
            state.pages.get(&address).cloned()
        };
        let (status, (mime, body)) = match page {
            Some(page) => ("200 OK", page),
            None => ("404 Not Found", ("text/plain", vec![])),
        };
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-type: {mime}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(&[head.as_bytes(), &body].concat()).ok()
    }
}

/// Leads every name to the server at this address.
pub fn fetcher_to(server: SocketAddr) -> Fetcher {
    Fetcher::leading_to(server, Duration::from_secs(30))
}

/// Another one for each number.
fn drawing(width: u32, height: u32, number: u32) -> Vec<u8> {
    let [_, red, green, blue] = (number * 7 + 1).to_be_bytes();
    let picture = RgbImage::from_pixel(width, height, Rgb([red, green, blue]));
    let mut bytes = vec![];
    let to = &mut Cursor::new(&mut bytes);
    picture.write_to(to, ImageFormat::Png).unwrap();
    bytes
}
