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

use crate::extract::metadata::{is_hidden, is_visible, without_login};
use crate::fetch::{decode, is_web};
use crate::sources::looks_private;
use crate::store::{NewFeed, Outline};

/// The largest file, in bytes. Whoever reads one from disk stops there.
pub const MAX_FILE: usize = 5_000_000;
/// How deep folders may be inside each other. The store needs the same limit.
pub(crate) const MAX_LEVELS: usize = 32;
const MAX_OUTLINES: usize = 20_000;
/// Different feeds. One in several folders counts once.
const MAX_FEEDS: usize = 5_000;
/// The longest tag, in bytes.
const MAX_TAG: usize = 20_000;
/// The longest address, in bytes.
const MAX_ADDRESS: usize = 2_048;
/// The longest name, in characters.
pub(crate) const MAX_NAME: usize = 500;
/// What stands before and after the outlines in a file that is written.
const START: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head>
    <title>feedstone</title>
  </head>
  <body>
"#;
const END: &str = "  </body>\n</opml>\n";
/// How deep the outlines are indented in it.
const INDENT: usize = 2;
/// The longest reference to a character, such as `&#x10FFFF;`, in bytes.
const MAX_REFERENCE: usize = 12;

/// What a file holds, in its order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub outlines: Vec<Outline>,
    /// How much was left out: outlines above a limit, or without the address of a feed, and the end
    /// of a file that is cut. A feed counts once, in however many places it was to be. What is
    /// inside a tag that cannot be read is not known.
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

/// Reads a file of any reader. One that is damaged gives what comes before the damage. [`write()`] can
/// write the result within the limits, so that it can be read again.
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
    let mut is_whole = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if is(tag.local_name().as_ref(), "outline") => tree.open(&tag),
            Ok(Event::End(tag)) if is(tag.local_name().as_ref(), "outline") => tree.close(),
            Ok(Event::End(tag)) if is(tag.local_name().as_ref(), "opml") => is_whole = true,
            Ok(Event::Eof) => break,
            // The definitions in a `DocType` are ignored, so no text can grow.
            Ok(_) => {}
            Err(_) => {
                is_whole = false;
                break;
            }
        }
    }
    if !is_whole {
        tree.skipped += 1;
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
    /// The length of `open` where a folder began that is left out with all that it holds.
    dropped_at: Option<usize>,
    /// What the file says about each feed.
    feeds: HashMap<Url, Known>,
    /// The feeds that were left out in some place.
    lost: HashSet<Url>,
    outlines: usize,
    skipped: u32,
    /// How many bytes the outlines may still take when they are written.
    room: usize,
}

#[derive(Default)]
struct Folder {
    name: String,
    children: Vec<Outline>,
    feeds: HashSet<Url>,
    /// Whether it is no folder if nothing is inside. See `Attributes`.
    is_other: bool,
}

/// The first name and site of a feed, which may stand in several places.
#[derive(Default)]
struct Known {
    name: Option<String>,
    site: Option<Url>,
}

impl Tree {
    fn new() -> Tree {
        Tree {
            folders: vec![Folder::default()],
            open: vec![],
            dropped_at: None,
            feeds: HashMap::new(),
            lost: HashSet::new(),
            outlines: 0,
            skipped: 0,
            room: MAX_FILE - START.len() - END.len(),
        }
    }

    fn open(&mut self, tag: &BytesStart) {
        self.outlines += 1;
        let is_dropped = self.dropped_at.is_some();
        let mut is_folder = false;
        // Before its attributes are read, because a tag can have very many.
        if self.outlines > MAX_OUTLINES || tag.len() > MAX_TAG {
            self.skipped += 1;
        } else {
            let attributes = Attributes::of(tag);
            let feed = attributes.feed.as_deref().map(web_address);
            match feed {
                Some(Some(url)) if !is_dropped => self.add_feed(url, &attributes),
                Some(Some(url)) => self.leave_out(url),
                Some(None) => self.skipped += 1,
                // That is still so for each folder in it.
                None if self.folders.len() > MAX_LEVELS => {
                    self.dropped_at.get_or_insert(self.open.len());
                    self.skipped += 1;
                }
                None => {
                    is_folder = true;
                    self.folders.push(Folder {
                        name: attributes.name(None).unwrap_or_default(),
                        is_other: attributes.is_other,
                        ..Folder::default()
                    });
                }
            }
        }
        // What is inside an outline that is no folder stands behind it.
        self.open.push(is_folder);
    }

    fn leave_out(&mut self, feed: Url) {
        if self.lost.insert(feed) {
            self.skipped += 1;
        }
    }

    fn close(&mut self) {
        let is_folder = self.open.pop() == Some(true);
        if self.dropped_at == Some(self.open.len()) {
            self.dropped_at = None;
        } else if is_folder {
            self.close_folder();
        }
    }

    fn close_folder(&mut self) {
        let Some(folder) = self.folders.pop() else {
            return;
        };
        if folder.is_other && folder.children.is_empty() {
            self.skipped += 1;
        } else if let Some(parent) = self.folders.last_mut() {
            parent.children.push(Outline::Folder {
                name: folder.name,
                children: folder.children,
            });
        }
    }

    fn add_feed(&mut self, url: Url, attributes: &Attributes) {
        if self.feeds.len() >= MAX_FEEDS && !self.feeds.contains_key(&url) {
            return self.leave_out(url);
        }
        let known = self.feeds.entry(url.clone()).or_default();
        if known.name.is_none() {
            known.name = attributes.name(Some(&url));
        }
        if known.site.is_none() {
            known.site = attributes.site(&url);
        }
        if let Some(folder) = self.folders.last_mut()
            && folder.feeds.insert(url.clone())
        {
            // `fit` adds the rest.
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
        let outlines = self.fit(file.children, INDENT);
        Import {
            outlines,
            skipped: self.skipped,
        }
    }

    /// Gives each feed the same name and site in all its places, and keeps what a file has room for
    /// when it is written. A small file can hold a feed with long texts in thousands of places.
    fn fit(&mut self, outlines: Vec<Outline>, level: usize) -> Vec<Outline> {
        let mut kept = vec![];
        for outline in outlines {
            match outline {
                Outline::Folder { name, children } => {
                    let ends = ">\n".len() + closing(level).len();
                    let fits = self.take_room(folder_tag(&name, level).len() + ends);
                    let children = self.fit(children, level + 1);
                    if fits {
                        kept.push(Outline::Folder { name, children });
                    } else {
                        self.skipped += 1;
                    }
                }
                Outline::Feed(feed) if self.room == 0 => self.leave_out(feed.url),
                Outline::Feed(mut feed) => {
                    if let Some(known) = self.feeds.get(&feed.url) {
                        feed.name.clone_from(&known.name);
                        feed.site.clone_from(&known.site);
                    }
                    let mut size = feed_tag(&feed, level).len();
                    if size > MAX_TAG {
                        feed.site = None;
                        size = feed_tag(&feed, level).len();
                    }
                    if self.take_room(size) {
                        kept.push(Outline::Feed(feed));
                    } else {
                        self.leave_out(feed.url);
                    }
                }
            }
        }
        kept
    }

    /// Once something does not fit, nothing after it does.
    fn take_room(&mut self, size: usize) -> bool {
        let left = self.room.checked_sub(size);
        self.room = left.unwrap_or(0);
        left.is_some()
    }
}

/// What an outline says. All is as in the file, and not blank.
#[derive(Default)]
struct Attributes {
    title: Option<String>,
    text: Option<String>,
    feed: Option<String>,
    site: Option<String>,
    link: Option<String>,
    /// Whether it has the address of something else than a feed, or a part that cannot be read and
    /// may be an address.
    is_other: bool,
}

impl Attributes {
    fn of(tag: &BytesStart) -> Attributes {
        let mut found = Attributes::default();
        let mut is_damaged = false;
        // The check would compare each attribute with all before it.
        for attribute in tag.attributes().with_checks(false) {
            let Ok(attribute) = attribute else {
                is_damaged = true;
                continue;
            };
            let key = attribute.key.local_name();
            let places = [
                ("title", &mut found.title),
                ("text", &mut found.text),
                ("xmlUrl", &mut found.feed),
                ("htmlUrl", &mut found.site),
                ("url", &mut found.link),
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
        found.is_other = is_damaged || found.site.is_some() || found.link.is_some();
        found
    }

    /// The first name that may be shown.
    fn name(&self, feed: Option<&Url>) -> Option<String> {
        let mut names = [&self.title, &self.text].into_iter().flatten();
        names.find_map(|name| {
            let whole = one_line(name);
            let name = clean_name(&whole);
            let is_shown = !name.is_empty()
                && !is_secret(&whole, feed)
                // Cutting can make it the address of the feed.
                && (name == whole || !is_secret(&name, feed));
            is_shown.then_some(name)
        })
    }

    /// The UI shows the site, so it must not hold the secrets of the feed.
    fn site(&self, feed: &Url) -> Option<Url> {
        let site = without_login(web_address(self.site.as_deref()?)?);
        (!is_own_address(&site, feed) && !looks_private(&site)).then_some(site)
    }
}

/// Whether a link is only the address of the feed itself, by http or https, and with or without a
/// last slash. The login and the fragment do not matter.
fn is_own_address(link: &Url, feed: &Url) -> bool {
    (link.host(), link.port(), link.query()) == (feed.host(), feed.port(), feed.query())
        && link.path().trim_end_matches('/') == feed.path().trim_end_matches('/')
}

/// Whether a name is an address that must not be seen: that of the feed itself, in any spelling, or
/// another one with a login or a token.
fn is_secret(name: &str, feed: Option<&Url>) -> bool {
    let name = name.trim();
    if name.len() > MAX_ADDRESS {
        return name.contains("://");
    }
    let name = match name.split_at_checked(5) {
        Some((scheme, rest)) if is(scheme, "feed:") => rest,
        _ => name,
    };
    let (url, is_link) = match Url::parse(name).ok().filter(is_web) {
        Some(url) => (Some(url), true),
        // Without a scheme, most are ordinary names, such as "me@home".
        None => {
            let link = format!("https://{}", name.trim_start_matches('/'));
            (Url::parse(&link).ok(), name.starts_with("//"))
        }
    };
    url.is_some_and(|url| {
        feed.is_some_and(|feed| is_own_address(&url, feed)) || (is_link && looks_private(&url))
    })
}

fn is(name: &str, expected: &str) -> bool {
    name.eq_ignore_ascii_case(expected)
}

/// An address of the web within the limit. A relative one is none.
pub(crate) fn web_address(address: &str) -> Option<Url> {
    let address = address.trim();
    // Parsing a long one is slow.
    if address.len() > MAX_ADDRESS {
        return None;
    }
    let url = Url::parse(address).ok()?;
    // It can be longer now, because of its escapes.
    (is_web(&url) && url.as_str().len() <= MAX_ADDRESS).then_some(url)
}

/// A name as it can stand in a file: one line, cut at its limit, without what hides or reorders
/// text. Empty when it shows nothing.
pub(crate) fn clean_name(name: &str) -> String {
    let name: String = one_line(name).chars().take(MAX_NAME).collect();
    if name.contains(is_visible) {
        name
    } else {
        String::new()
    }
}

fn one_line(name: &str) -> String {
    let is_bad = |c: char| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}');
    let shown = name.chars().filter(|c| !is_hidden(*c));
    shown.map(|c| if is_bad(c) { ' ' } else { c }).collect()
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
    let mut file = String::from(START);
    write_all(&mut file, outlines, INDENT);
    file + END
}

fn write_all(file: &mut String, outlines: &[Outline], level: usize) {
    for outline in outlines {
        match outline {
            Outline::Folder { name, children } => {
                file.push_str(&folder_tag(name, level));
                if children.is_empty() {
                    file.push_str("/>\n");
                    continue;
                }
                file.push_str(">\n");
                write_all(file, children, level + 1);
                file.push_str(&closing(level));
            }
            Outline::Feed(feed) => file.push_str(&feed_tag(feed, level)),
        }
    }
}

/// The tag without its end, which is another one for an empty folder.
fn folder_tag(name: &str, level: usize) -> String {
    let mut tag = format!("{}<outline", indent(level));
    write_name(&mut tag, name);
    tag
}

fn closing(level: usize) -> String {
    format!("{}</outline>\n", indent(level))
}

fn feed_tag(feed: &NewFeed, level: usize) -> String {
    let mut tag = format!("{}<outline", indent(level));
    write_attribute(&mut tag, "type", "rss");
    write_name(&mut tag, feed.name.as_deref().unwrap_or_default());
    write_attribute(&mut tag, "xmlUrl", feed.url.as_str());
    if let Some(site) = &feed.site {
        write_attribute(&mut tag, "htmlUrl", site.as_str());
    }
    tag + "/>\n"
}

fn indent(level: usize) -> String {
    "  ".repeat(level)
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
