//! RSS, Atom and JSON Feed.

use std::borrow::Cow;
use std::collections::HashMap;
use std::iter;

use feed_rs::model::{Entry, Feed, FeedType, Link, LinkTarget, MediaObject, Person, Text};
use feed_rs::parser::Builder;
use jiff::{ZonedDateTime, tz::TimeZone};
use url::Url;

use super::ending::drop_repeats;
use super::excerpt::{Extent, ItemText, are_excerpts, leaves_out_pictures};
use super::json::{JsonFile, TrimmedJson, trim_json};
use super::trim::{MAX_AUTHORS_READ, NOT_AN_ADDRESS, Trimmed, join_surrogates, trim_xml};
use super::{Audio, ParsedFeed, ParsedItem, Resolution, Source, SourceError};
use crate::blocks::{Block, fit, plain_text};
use crate::extract::convert::convert_html;
use crate::extract::date::read_date;
use crate::extract::metadata::{
    ArticleDate, FeedValues, feed_link, feed_metadata, start_of, without_login, without_tracking,
};
use crate::extract::words::count_words;
use crate::fetch::{Request, Response, is_web};
use crate::hash::fnv1a;
use crate::store::is_spelling_of;

/// The feed of a daily podcast can have more than 20 MB.
const MAX_BYTES: usize = 30_000_000;
/// Longest address that relative links in content are resolved against, in bytes. Every such link
/// repeats it.
const MAX_BASE: usize = 500;
/// Longest key, in bytes. Every item is stored with one.
const MAX_KEY: usize = 500;
/// Memory for the content of a whole feed, in bytes. Repeated addresses and very short paragraphs
/// make it many times as long as the feed.
const MAX_CONTENT: usize = 80_000_000;
/// The part of it that images and other media leave free, so that every item can have its text.
const FOR_TEXT: usize = MAX_CONTENT / 2;
/// With less room than this, no content is read: it would take memory only to be left out.
const MIN_ROOM: usize = 1_000;

/// The longest time that an episode can have, in seconds: 7 days.
const MAX_SECONDS: f64 = 604_800.0;
/// How the names of files with sound end.
const AUDIO_ENDS: [&str; 7] = ["mp3", "m4a", "aac", "ogg", "opus", "wav", "flac"];

/// The services whose terms allow reading the feed but not the pages. Their publications can have a
/// domain of their own, where only the feed tells who made it.
const FEED_ONLY: [&str; 2] = ["Substack", "Medium"];
/// How the address of the picture ends that Medium gives whoever has none: its own logo.
const LOGO_OF_MEDIUM: &str = "/1*TGH72Nnw24QL3iV9IOm4VA.png";

/// Any address that answers with a feed.
pub struct FeedSource;

impl Source for FeedSource {
    fn id(&self) -> &'static str {
        "feed"
    }

    fn resolve(&self, link: &Url) -> Option<Resolution> {
        is_web(link).then(|| Resolution::Feed(link.clone()))
    }

    fn reads(&self, _feed: &Url) -> bool {
        true
    }

    fn plan(&self, feed: &Url) -> Request {
        Request {
            url: feed.clone(),
            max_bytes: MAX_BYTES,
            etag: None,
            last_modified: None,
            read: None,
        }
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let body = response.body.trim_start_matches('\u{feff}').trim_start();
        let (body, has_items, json_authors, json_files) = if body.starts_with('{') {
            let TrimmedJson {
                json,
                authors,
                files,
            } = trim_json(body)?;
            (json, false, authors, files)
        } else {
            let Trimmed { xml, has_items } = trim_xml(body, response.final_url.as_str().len())?;
            (xml, has_items, vec![], vec![])
        };
        let url = &without_login(response.final_url.clone());
        let mut feed = Builder::new()
            .base_uri(Some(url))
            // `convert_html` is the only path from HTML to blocks.
            .sanitize_content(false)
            .timestamp_parser(feed_date)
            // The usual one gives a random ID to an item without a link. See `key`.
            .id_generator(|_, _, _| String::new())
            .build()
            .parse(body.as_bytes())
            .map_err(|_| SourceError::Malformed)?;
        // Large, and not needed while the items are converted.
        drop(body);

        let entries = std::mem::take(&mut feed.entries);
        // An old format whose elements have other names, such as Atom 0.3.
        if entries.is_empty() && (has_items || feed.title.is_none()) {
            return Err(SourceError::Malformed);
        }
        // Checked here once, because these can be very long and every item gets them.
        let shared = FeedValues {
            title: feed
                .title
                .as_ref()
                .map(|title| title_text(title, &feed, url)),
            // Items of an Atom feed without an author have the feed's. RSS has no such rule.
            authors: match feed.feed_type {
                FeedType::Atom => names(&feed.authors, url),
                _ => json_authors,
            },
            language: feed.language.as_deref(),
            ..FeedValues::default()
        };
        let shared = feed_metadata(shared, url, "");
        let channel = Channel {
            url,
            title: shared.title.map_or(String::new(), |title| title.value),
            authors: shared.authors.map_or(vec![], |authors| authors.value),
            language: shared.language.map(|language| language.value),
            feed: &feed,
        };
        let mut room = MAX_CONTENT;
        // `feed-rs` gives one entry for each item of JSON, in their order.
        let files = json_files.into_iter().chain(iter::repeat_with(Vec::new));
        let items = entries.into_iter().zip(files);
        let items = items.map(|(entry, files)| channel.item(entry, &files, &mut room));
        let (mut items, parts, extents): (Vec<_>, Vec<_>, Vec<_>) = items.collect();
        let excerpts = are_excerpts(&extents);
        for (item, key) in items.iter_mut().zip(keys(parts)) {
            item.key = key;
        }
        for ((item, (_, has_content)), is_excerpt) in items.iter_mut().zip(extents).zip(excerpts) {
            item.is_excerpt = is_excerpt;
            if !has_content && !is_excerpt {
                // It is the article itself.
                item.metadata.description = None;
            }
        }
        let pictures = feed.logo.iter().chain(&feed.icon);
        let mut pictures = pictures.filter_map(|picture| feed_link(url, &picture.uri));
        Ok(ParsedFeed {
            items,
            picture: pictures.find(|picture| {
                !is_spelling_of(picture, url) && !picture.path().ends_with(LOGO_OF_MEDIUM)
            }),
            // Some feeds give their own address as the site's.
            site: main_link(&feed.links, url).filter(|site| !is_spelling_of(site, url)),
            title: channel.title,
            no_pages: feed.generator.as_ref().is_some_and(|generator| {
                let name = generator.content.trim();
                FEED_ONLY.iter().any(|only| name.eq_ignore_ascii_case(only))
            }),
        })
    }
}

/// What the items of one feed share.
struct Channel<'a> {
    /// The feed's address.
    url: &'a Url,
    title: String,
    authors: Vec<String>,
    language: Option<String>,
    feed: &'a Feed,
}

impl Channel<'_> {
    /// An item, with what decides its key and whether it is an excerpt: the parts of the key, how
    /// much of the text it seems to have, and whether it has content besides a description. `room`
    /// is what the content of this and later items may take. Once it is used up, the others keep only
    /// what is beside their content. `json_files` are its files when the feed is JSON.
    fn item(
        &self,
        entry: Entry,
        json_files: &[JsonFile],
        room: &mut usize,
    ) -> (ParsedItem, Vec<String>, (Extent, bool)) {
        let own_link = main_link(&entry.links, self.url);
        let link = own_link.clone().or_else(|| self.link_in_id(&entry.id));
        let page = link.as_ref().unwrap_or(self.url);
        let mut base = entry
            .base
            .as_deref()
            .and_then(|base| feed_link(page, base))
            .unwrap_or_else(|| page.clone());
        if base.as_str().len() > MAX_BASE
            && let Ok(root) = base.join("/")
        {
            base = root;
        }

        let has_room = *room >= MIN_ROOM;
        let to_blocks = |html: Option<Cow<str>>| {
            let html = html.filter(|_| has_room);
            html.map_or(vec![], |html| blocks(&html, &base))
        };
        let summary_html = entry.summary.as_ref().map(|text| match self.is_rss() {
            true => Cow::from(&text.content),
            false => html(text),
        });
        let content_html = self.content(&entry);
        let shown_html = content_html.as_deref().or(summary_html.as_deref());
        let lacks_pictures = shown_html.is_some_and(leaves_out_pictures);
        // Without a title the text tells the item from others, so then it is needed as it came.
        // Its key changes when more or less room is left for it another time, and then it is stored
        // again. That is only for an item without an ID or a link, in a feed that is made to be huge.
        let unread = shown_html.filter(|_| !has_room && entry.title.is_none());
        let unread = unread.map(String::from);
        let mut summary = to_blocks(summary_html);
        let content = to_blocks(content_html);
        if summary.is_empty() && content.is_empty() {
            let mut media = entry.media.iter();
            let description = media.find_map(|media| media.description.as_ref());
            summary = to_blocks(description.map(media_html));
        }
        let summary_text = plain_text(&summary);
        let has_content = !content.is_empty();
        let content_text = has_content.then(|| plain_text(&content));
        let text = content_text.as_deref().unwrap_or(&summary_text);

        let published = entry.published.as_ref().map(article_date);
        let updated = entry.updated.as_ref().map(article_date);
        let mut authors = names(&entry.authors, self.url);
        if authors.is_empty() {
            authors.clone_from(&self.authors);
        }
        let mut metadata = feed_metadata(
            FeedValues {
                title: entry
                    .title
                    .as_ref()
                    .map(|title| title_text(title, self.feed, self.url)),
                authors,
                published,
                // For RSS, `feed-rs` copies the first date into the second.
                updated: updated.filter(|_| !self.is_rss() || updated != published),
                description: Some(&summary_text),
                image: image(&entry.media),
                language: entry.language.as_deref().or(self.language.as_deref()),
                site_name: Some(&self.title),
            },
            self.url,
            text,
        );
        let key_text = unread.as_deref().unwrap_or(text);
        let key_parts = self.key_parts(&entry, own_link.as_ref(), key_text);
        let mut blocks = if has_content { content } else { summary };
        let item_text = ItemText {
            blocks: &blocks,
            text,
            words: metadata.word_count,
            has_title: metadata.title.is_some(),
            description: has_content.then_some(&summary_text),
        };
        let mut extent = item_text.extent();
        let mut links = entry.links.iter();
        let discussion = links
            .find(|link| link.target == Some(LinkTarget::Comments))
            .and_then(|link| feed_link(self.url, &link.href))
            .filter(|link| !is_spelling_of(link, self.url));
        let audio = self.audio(&entry, json_files);
        let raw_tags: Vec<_> = entry.categories.into_iter().map(|tag| tag.term).collect();
        if drop_repeats(&mut blocks, &metadata, link.as_ref(), &raw_tags) {
            metadata.word_count = count_words(&plain_text(&blocks));
        }
        if fit(&mut blocks, room, FOR_TEXT) || !has_room {
            extent = Extent::Cut;
        }

        let item = ParsedItem {
            key: String::new(),
            link,
            metadata,
            raw_tags,
            blocks,
            is_excerpt: false,
            lacks_pictures,
            discussion,
            points: None,
            audio,
        };
        (item, key_parts, (extent, has_content))
    }

    /// The first file that says it is audio, or else the first that says nothing useful but has the
    /// name of one.
    fn audio(&self, entry: &Entry, json_files: &[JsonFile]) -> Option<Audio> {
        let of_entry = || entry.media.iter().find_map(|media| media.duration);
        let files = entry.media.iter().flat_map(|media| &media.content);
        let files = files.filter_map(|file| {
            Some(File {
                link: file.url.as_ref()?.as_str(),
                kind: file.content_type.as_ref().map(|kind| kind.as_str()),
                seconds: file
                    .duration
                    .or_else(of_entry)
                    .map(|time| time.as_secs_f64()),
            })
        });
        let links = entry.links.iter();
        let links = links.filter(|link| link.rel.as_deref() == Some("enclosure"));
        let links = links.map(|link| File {
            link: &link.href,
            kind: link.media_type.as_deref(),
            seconds: None,
        });
        let of_json = json_files.iter().filter_map(|file| {
            Some(File {
                link: file.url.0.as_deref()?,
                kind: file.mime_type.0.as_deref(),
                seconds: file
                    .duration_in_seconds
                    .0
                    .as_ref()
                    .and_then(|time| time.parse().ok()),
            })
        });
        let files: Vec<_> = files.chain(links).chain(of_json).collect();
        let find = |kind, is_wanted: fn(&Url) -> bool| {
            let mut files = files.iter().filter(|file| file.kind() == kind);
            files.find_map(|file| {
                let audio = Audio {
                    url: self.url.join(file.link).ok()?,
                    seconds: file.seconds(),
                };
                audio
                    .checked()
                    .filter(|audio| is_wanted(&audio.url) && !is_spelling_of(&audio.url, self.url))
            })
        };
        find(FileKind::Audio, |_| true).or_else(|| find(FileKind::Unknown, has_audio_name))
    }

    /// The address in an RSS item's `guid`, unless the feed says that it is none.
    fn link_in_id(&self, id: &str) -> Option<Url> {
        // Joined to the feed's address, any text would be a link.
        let is_address = self.is_rss() && !id.starts_with(NOT_AN_ADDRESS) && Url::parse(id).is_ok();
        is_address.then(|| feed_link(self.url, id))?
    }

    /// What tells the item from others, in the order in which it is needed: its ID, its link, its
    /// title or how its text begins, its date and, without a title, its whole text. See `keys`.
    fn key_parts(&self, entry: &Entry, link: Option<&Url>, text: &str) -> Vec<String> {
        let title = entry.title.as_ref().map(|title| title.content.as_str());
        // Entries without a title may all begin with the same words, so there the whole text counts.
        let text_hash = title
            .is_none()
            .then(|| format!("{:016x}", fnv1a(text.as_bytes())));
        let title: String = title.unwrap_or(text).chars().take(200).collect();
        let date = entry.published.as_ref().map(ZonedDateTime::timestamp);
        let date = date.map_or(String::new(), |date| date.to_string());
        let link = link.map(|link| String::from(without_tracking(link)));
        let id = Some(id(entry)).filter(|id| !id.is_empty());
        if id.is_none() && link.is_none() {
            let start = [format!("{date} {title}")];
            return start.into_iter().chain(text_hash).collect();
        }
        let page = id.map(limited).into_iter().chain(link);
        page.chain([title, date]).chain(text_hash).collect()
    }

    fn is_rss(&self) -> bool {
        is_rss(self.feed)
    }

    /// The item's full content as HTML. Images and other data in `content` are left out.
    fn content<'e>(&self, entry: &'e Entry) -> Option<Cow<'e, str>> {
        let content = entry.content.as_ref()?;
        let body = content.body.as_deref()?;
        match content.content_type.as_str() {
            // `feed-rs` gives plain Atom content as HTML, but not that of a JSON Feed.
            "text/plain" if self.feed.feed_type == FeedType::JSON => Some(paragraphs(body).into()),
            kind if kind.starts_with("text/") || kind.contains("html") => Some(body.into()),
            _ => None,
        }
    }
}

/// A file that belongs to an item.
struct File<'a> {
    link: &'a str,
    kind: Option<&'a str>,
    seconds: Option<f64>,
}

#[derive(PartialEq)]
enum FileKind {
    Audio,
    Unknown,
    Other,
}

impl File<'_> {
    fn kind(&self) -> FileKind {
        let kind = self.kind.unwrap_or_default().trim().to_ascii_lowercase();
        match kind.split_once('/') {
            Some(("audio", _)) => FileKind::Audio,
            None | Some((_, "octet-stream")) => FileKind::Unknown,
            _ => FileKind::Other,
        }
    }

    /// How long it is, unless that cannot be.
    fn seconds(&self) -> Option<u32> {
        let seconds = self
            .seconds
            .filter(|time| (1.0..=MAX_SECONDS).contains(time));
        seconds.map(|time| time as u32)
    }
}

fn has_audio_name(url: &Url) -> bool {
    let ending = url.path().rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| {
        AUDIO_ENDS
            .iter()
            .any(|end| ending.eq_ignore_ascii_case(end))
    })
}

/// The first part of each item, with as many more as it takes to tell it from the others. An item
/// that is alone keeps its key when its title changes.
fn keys(parts: Vec<Vec<String>>) -> Vec<String> {
    let mut parts: Vec<_> = parts.into_iter().map(Vec::into_iter).collect();
    let mut keys: Vec<_> = parts.iter_mut().filter_map(Iterator::next).collect();
    loop {
        let mut seen = HashMap::new();
        for key in &keys {
            *seen.entry(key.clone()).or_insert(0) += 1;
        }
        let mut is_done = true;
        for (key, parts) in keys.iter_mut().zip(&mut parts) {
            if seen[key] > 1
                && let Some(part) = parts.next()
            {
                *key = format!("{key} {part}");
                is_done = false;
            }
        }
        if is_done {
            return keys.iter().map(|key| limited(key)).collect();
        }
    }
}

/// A key within its limit. A hash stands for the rest.
fn limited(key: &str) -> String {
    if key.len() <= MAX_KEY {
        return key.to_string();
    }
    let hash = format!(" {:016x}", fnv1a(key.as_bytes()));
    start_of(key, MAX_KEY - hash.len()).to_string() + &hash
}

fn id(entry: &Entry) -> &str {
    entry.id.trim_start_matches(NOT_AN_ADDRESS).trim()
}

fn is_rss(feed: &Feed) -> bool {
    !matches!(feed.feed_type, FeedType::Atom | FeedType::JSON)
}

/// A title as text. RSS does not say whether titles are HTML: most are text with entities, so tags
/// in them stay visible.
fn title_text(title: &Text, feed: &Feed, url: &Url) -> String {
    let html = match is_rss(feed) {
        true => title.content.replace('<', "&lt;").into(),
        false => html(title),
    };
    plain_text(&blocks(&html, url))
}

fn blocks(html: &str, base: &Url) -> Vec<Block> {
    convert_html(&join_surrogates(html), base)
}

/// The description of a video or episode as HTML. Many are HTML without saying so.
fn media_html(text: &Text) -> Cow<'_, str> {
    let has_tags = ["</", "<br", "<p>"]
        .iter()
        .any(|tag| text.content.contains(tag));
    match has_tags {
        true => Cow::from(&text.content),
        false => html(text),
    }
}

/// Text from Atom or a JSON Feed, which say what it is, as HTML.
fn html(text: &Text) -> Cow<'_, str> {
    match text.content_type.as_str() {
        "text/plain" => paragraphs(&text.content).into(),
        _ => Cow::from(&text.content),
    }
}

/// Plain text as HTML, where an empty line separates paragraphs.
fn paragraphs(text: &str) -> String {
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;");
    let mut html = String::from("<p>");
    for line in escaped.lines() {
        html.push_str(line);
        html.push_str(match line.trim().is_empty() {
            true => "<p>",
            false => "<br>",
        });
    }
    html
}

/// The first link to the page itself, and not to comments, files or the feed.
fn main_link(links: &[Link], base: &Url) -> Option<Url> {
    links
        .iter()
        .filter(|link| {
            let kind = link.media_type.as_deref();
            link.target.is_none()
                && link.rel.as_deref().is_none_or(|rel| rel == "alternate")
                && kind.is_none_or(|kind| kind.contains("html"))
        })
        .find_map(|link| feed_link(base, &link.href))
}

fn names(people: &[Person], base: &Url) -> Vec<String> {
    let names = people.iter().filter_map(|person| person.name.as_deref());
    names
        .take(MAX_AUTHORS_READ)
        .map(|name| name_text(name, base))
        .collect()
}

/// A name as text. Some RSS feeds have HTML around it.
fn name_text(name: &str, base: &Url) -> String {
    match name.contains('<') {
        true => plain_text(&blocks(name, base)),
        false => name.to_string(),
    }
}

/// The first attached image, or else the preview of a video or episode.
fn image(media: &[MediaObject]) -> Option<&str> {
    let files = media.iter().flat_map(|media| &media.content);
    let mut images = files.filter(|file| {
        // The images of a JSON Feed have no type.
        let kind = file.content_type.as_ref();
        kind.is_none_or(|kind| kind.as_str().starts_with("image/"))
    });
    let mut previews = media.iter().flat_map(|media| &media.thumbnails);
    images
        .find_map(|file| file.url.as_ref().map(Url::as_str))
        .or_else(|| previews.next().map(|preview| preview.image.uri.as_str()))
}

/// Passes a date through `feed-rs`, which has no place for `exact`. The unknown time zone marks a
/// date that is not.
fn feed_date(text: &str) -> Option<ZonedDateTime> {
    let date = read_date(text)?;
    let mark = if date.exact {
        TimeZone::UTC
    } else {
        TimeZone::unknown()
    };
    Some(date.at.to_zoned_datetime(mark))
}

/// Undoes the mark that `feed_date` makes.
fn article_date(date: &ZonedDateTime) -> ArticleDate {
    ArticleDate {
        at: date.timestamp(),
        exact: !date.time_zone().is_unknown(),
    }
}
