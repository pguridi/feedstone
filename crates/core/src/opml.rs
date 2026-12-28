//! Lists of feeds as OPML files, for moving between readers.
//!
//! A file is outside content. Nothing in it is fetched here, and no address is changed.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use encoding_rs::{UTF_16BE, UTF_16LE};
use quick_xml::Reader;
use quick_xml::escape::{escape, resolve_xml_entity};
use quick_xml::events::{BytesRef, BytesStart, Event};
use url::Url;

use crate::extract::metadata::{is_address_of, without_login};
use crate::fetch::{decode, is_web};
use crate::store::{NewFeed, Outline};

/// The largest file, in bytes. Whoever reads one from disk stops there.
pub const MAX_FILE: usize = 5_000_000;
/// How deep folders may be inside each other.
const MAX_LEVELS: usize = 32;
const MAX_OUTLINES: usize = 20_000;
/// Different feeds. One in several folders counts once.
const MAX_FEEDS: usize = 5_000;
/// The longest tag, in bytes.
const MAX_TAG: usize = 20_000;
/// The longest address, in bytes.
const MAX_ADDRESS: usize = 2_048;
/// The longest name, in characters.
const MAX_NAME: usize = 500;
/// The longest reference to a character, such as `&#x10FFFF;`, in bytes.
const MAX_REFERENCE: usize = 12;

/// What a file holds, in its order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub outlines: Vec<Outline>,
    /// How many outlines were left out: above a limit, cut off, or without the address of a feed.
    pub skipped: u32,
}

/// Why a file cannot be read. The messages are for developers and hold nothing of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpmlError {
    #[error("not a list of feeds")]
    NotOpml,
    #[error("the file is too large")]
    TooLarge,
}

/// Reads a file of any reader. One that is damaged gives what comes before the damage.
pub fn read(bytes: &[u8]) -> Result<Import, OpmlError> {
    if bytes.len() > MAX_FILE {
        return Err(OpmlError::TooLarge);
    }
    let text = match bytes {
        // UTF-16 without a byte order mark.
        [b'<', 0, ..] => UTF_16LE.decode(bytes).0.into_owned(),
        [0, b'<', ..] => UTF_16BE.decode(bytes).0.into_owned(),
        _ => decode(bytes, None),
    };
    let mut reader = Reader::from_str(&text);
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    config.check_end_names = false;
    config.expand_empty_elements = true;

    // Until the first tag, which says what the file is.
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if is(tag.local_name().as_ref(), "opml") => break,
            Ok(Event::Decl(_) | Event::DocType(_) | Event::Comment(_) | Event::PI(_)) => {}
            Ok(Event::Text(text)) if text.trim().is_empty() => {}
            _ => return Err(OpmlError::NotOpml),
        }
    }
    let mut tree = Tree::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if is(tag.local_name().as_ref(), "outline") => tree.open(&tag),
            Ok(Event::End(tag)) if is(tag.local_name().as_ref(), "outline") => tree.close(),
            Ok(Event::Eof) => break,
            // The definitions in a `DocType` are ignored, so no text can grow.
            Ok(_) => {}
            Err(_) => {
                tree.skipped += 1;
                break;
            }
        }
    }
    Ok(tree.finish())
}

/// The part of the file that was read. It has its own stack, because a file can be nested deeper
/// than functions can call each other.
struct Tree {
    /// The folders that are open. The first one is the file itself.
    folders: Vec<Folder>,
    /// For each outline that is open, whether it is the last of `folders`.
    open: Vec<bool>,
    /// How many outlines are open from one that is left out with all that it holds.
    dropped: usize,
    /// What the file says about each feed.
    feeds: HashMap<Url, Known>,
    outlines: usize,
    skipped: u32,
}

#[derive(Default)]
struct Folder {
    name: String,
    children: Vec<Outline>,
    feeds: HashSet<Url>,
    /// Whether it has an address, so that it is a link if nothing is inside.
    is_link: bool,
}

/// The first name and site of a feed, which may stand in several places.
struct Known {
    name: Option<String>,
    site: Option<Url>,
}

impl Tree {
    fn new() -> Tree {
        Tree {
            folders: vec![Folder::default()],
            open: vec![],
            dropped: 0,
            feeds: HashMap::new(),
            outlines: 0,
            skipped: 0,
        }
    }

    fn open(&mut self, tag: &BytesStart) {
        self.outlines += 1;
        if self.dropped > 0 {
            self.dropped += 1;
            self.skipped += 1;
            return;
        }
        let mut is_folder = false;
        // Before its attributes are read, because a tag can have very many.
        if self.outlines > MAX_OUTLINES || tag.len() > MAX_TAG {
            self.skipped += 1;
        } else {
            let attributes = Attributes::of(tag);
            if let Some(address) = attributes.feed {
                self.add_feed(&address, attributes.name, attributes.site);
            } else if self.folders.len() > MAX_LEVELS {
                self.dropped = 1;
                self.skipped += 1;
                return;
            } else {
                is_folder = true;
                self.folders.push(Folder {
                    name: attributes.name,
                    is_link: attributes.is_link,
                    ..Folder::default()
                });
            }
        }
        // What is inside an outline that is no folder stands behind it.
        self.open.push(is_folder);
    }

    fn close(&mut self) {
        if self.dropped > 0 {
            self.dropped -= 1;
        } else if self.open.pop() == Some(true) {
            self.close_folder();
        }
    }

    fn close_folder(&mut self) {
        let Some(folder) = self.folders.pop() else {
            return;
        };
        if folder.is_link && folder.children.is_empty() {
            self.skipped += 1;
        } else if let Some(parent) = self.folders.last_mut() {
            parent.children.push(Outline::Folder {
                name: folder.name,
                children: folder.children,
            });
        }
    }

    fn add_feed(&mut self, address: &str, name: String, site: Option<String>) {
        let Some(url) = web_address(address) else {
            self.skipped += 1;
            return;
        };
        if self.feeds.len() >= MAX_FEEDS && !self.feeds.contains_key(&url) {
            self.skipped += 1;
            return;
        }
        let name = Some(name).filter(|name| !name.is_empty());
        // The UI shows the site, so it must not hold the secrets of the feed.
        let site = site
            .and_then(|site| web_address(&site))
            .filter(|site| !is_address_of(site, &url))
            .map(without_login);
        let known = self.feeds.entry(url.clone());
        let known = known.or_insert(Known {
            name: None,
            site: None,
        });
        known.name = known.name.take().or(name);
        known.site = known.site.take().or(site);
        if let Some(folder) = self.folders.last_mut()
            && folder.feeds.insert(url.clone())
        {
            // `finish` adds the rest.
            folder.children.push(Outline::Feed(NewFeed {
                url,
                name: None,
                site: None,
            }));
        }
    }

    fn finish(mut self) -> Import {
        // A file that was cut leaves folders open.
        while self.folders.len() > 1 {
            self.close_folder();
        }
        let file = self.folders.pop().unwrap_or_default();
        let mut outlines = file.children;
        describe(&mut outlines, &self.feeds);
        Import {
            outlines,
            skipped: self.skipped,
        }
    }
}

/// Gives each feed the same name and site in all its places.
fn describe(outlines: &mut [Outline], feeds: &HashMap<Url, Known>) {
    for outline in outlines {
        match outline {
            Outline::Folder { children, .. } => describe(children, feeds),
            Outline::Feed(feed) => {
                if let Some(known) = feeds.get(&feed.url) {
                    feed.name.clone_from(&known.name);
                    feed.site.clone_from(&known.site);
                }
            }
        }
    }
}

/// What an outline says. Addresses are as in the file, and never empty.
struct Attributes {
    name: String,
    feed: Option<String>,
    site: Option<String>,
    /// Whether it has an address that is not of a feed.
    is_link: bool,
}

impl Attributes {
    fn of(tag: &BytesStart) -> Attributes {
        let [mut title, mut text, mut feed, mut site, mut link] = [const { None }; 5];
        // The check would compare each attribute with all before it.
        for attribute in tag.attributes().with_checks(false).flatten() {
            let key = attribute.key.local_name();
            let places = [
                ("title", &mut title),
                ("text", &mut text),
                ("xmlUrl", &mut feed),
                ("htmlUrl", &mut site),
                ("url", &mut link),
            ];
            let mut places = places.into_iter();
            let Some((_, place)) = places.find(|(name, _)| is(key.as_ref(), name)) else {
                continue;
            };
            let value = unescape(&attribute.value);
            if place.is_none() && !value.trim().is_empty() {
                *place = Some(value);
            }
        }
        let names = [title, text];
        let mut names = names.iter().flatten().map(|name| clean_name(name));
        Attributes {
            name: names.find(|name| !name.is_empty()).unwrap_or_default(),
            is_link: site.is_some() || link.is_some(),
            feed,
            site,
        }
    }
}

fn is(name: &str, expected: &str) -> bool {
    name.eq_ignore_ascii_case(expected)
}

fn web_address(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    (is_web(&url) && url.as_str().len() <= MAX_ADDRESS).then_some(url)
}

/// A name as it can stand in a file: one line, cut at its limit. Empty when it is blank.
fn clean_name(name: &str) -> String {
    let is_bad = |c: char| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}');
    let name = name.chars().take(MAX_NAME);
    let name: String = name.map(|c| if is_bad(c) { ' ' } else { c }).collect();
    if name.trim().is_empty() {
        return String::new();
    }
    name
}

/// Resolves the five entities of XML and numbers of characters. Any other `&` is only a character:
/// many files have addresses that are not escaped.
fn unescape(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        text.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest
            .bytes()
            .take(MAX_REFERENCE)
            .position(|byte| byte == b';');
        match end.and_then(|end| Some((resolve(&rest[..end])?, end))) {
            Some((c, end)) => {
                text.push(c);
                rest = &rest[end + 1..];
            }
            None => text.push('&'),
        }
    }
    text + rest
}

fn resolve(name: &str) -> Option<char> {
    match resolve_xml_entity(name) {
        Some(text) => text.chars().next(),
        None => BytesRef::new(name).resolve_char_ref().ok()?,
    }
}

/// Writes a file that [`read`] gives back equal, within its limits. The same list gives the same
/// bytes, so it says neither when nor by whom it was made.
pub fn write(outlines: &[Outline]) -> String {
    let mut file = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head>
    <title>feedstone</title>
  </head>
  <body>
"#,
    );
    write_all(&mut file, outlines, 2);
    file.push_str("  </body>\n</opml>\n");
    file
}

fn write_all(file: &mut String, outlines: &[Outline], level: usize) {
    let indent = "  ".repeat(level);
    for outline in outlines {
        match outline {
            Outline::Folder { name, children } => {
                file.push_str(&indent);
                file.push_str("<outline");
                write_name(file, name);
                if children.is_empty() {
                    file.push_str("/>\n");
                    continue;
                }
                file.push_str(">\n");
                write_all(file, children, level + 1);
                file.push_str(&indent);
                file.push_str("</outline>\n");
            }
            Outline::Feed(feed) => {
                file.push_str(&indent);
                file.push_str(r#"<outline type="rss""#);
                write_name(file, feed.name.as_deref().unwrap_or_default());
                write_attribute(file, "xmlUrl", feed.url.as_str());
                if let Some(site) = &feed.site {
                    write_attribute(file, "htmlUrl", site.as_str());
                }
                file.push_str("/>\n");
            }
        }
    }
}

/// Readers differ in which of the two they show.
fn write_name(file: &mut String, name: &str) {
    let name = clean_name(name);
    write_attribute(file, "text", &name);
    write_attribute(file, "title", &name);
}

fn write_attribute(file: &mut String, name: &str, value: &str) {
    // Writing to a string never fails.
    let _ = write!(file, r#" {name}="{}""#, escape(value));
}
