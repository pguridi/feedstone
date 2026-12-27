//! RSS, Atom and JSON Feed.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use feed_rs::model::{Entry, Feed, FeedType, Link, MediaObject, Person, Text};
use feed_rs::parser::Builder;
use jiff::{
    Timestamp, ZonedDateTime, civil,
    fmt::{rfc2822, temporal},
    tz::{Offset, TimeZone},
};
use url::Url;

use super::json::trim_json;
use super::trim::{NOT_AN_ADDRESS, Trimmed, join_surrogates, trim_xml};
use super::{ParsedFeed, ParsedItem, Source, SourceError};
use crate::blocks::{Block, plain_text};
use crate::extract::convert::convert_html;
use crate::extract::metadata::{
    ArticleDate, FeedValues, Metadata, feed_metadata, start_of, web_link, without_tracking,
};
use crate::fetch::{Request, Response};
use crate::hash::fnv1a;

const MAX_BYTES: usize = 10_000_000;
/// A description with fewer words is taken for an excerpt. If it was the whole post after all, the
/// page has no more to offer and nothing is lost.
const MIN_WORDS: u32 = 150;
/// Longest address that relative links in content are resolved against, in bytes. Every such link
/// repeats it.
const MAX_BASE: usize = 500;
/// Longest text read as a date, in bytes.
const MAX_DATE: usize = 100;
/// Authors read of one item. A name may be HTML, which takes time to read.
const MAX_AUTHORS: usize = 100;
/// Longest key, in bytes. Every item is stored with one.
const MAX_KEY: usize = 500;

/// Any address that answers with a feed.
pub struct FeedSource;

impl Source for FeedSource {
    fn id(&self) -> &'static str {
        "feed"
    }

    fn recognises(&self, link: &Url) -> bool {
        matches!(link.scheme(), "http" | "https")
    }

    fn plan(&self, link: &Url) -> Vec<Request> {
        vec![Request {
            url: link.clone(),
            max_bytes: MAX_BYTES,
            etag: None,
            last_modified: None,
        }]
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let body = response.body.trim_start_matches('\u{feff}').trim_start();
        let (body, has_items, json_authors) = if body.starts_with('{') {
            let (json, authors) = trim_json(body)?;
            (json, false, authors)
        } else {
            let Trimmed { xml, has_items } = trim_xml(body)?;
            (xml, has_items, vec![])
        };
        let url = &response.final_url;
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
        let mut ids = HashSet::new();
        let repeated = entries.iter().map(id);
        let repeated: HashSet<String> = repeated
            .filter(|id| !ids.insert(*id))
            .map(String::from)
            .collect();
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
            repeated,
            feed: &feed,
        };
        let items = entries.into_iter().map(|entry| channel.item(entry));
        let mut items: Vec<_> = items.collect();
        tell_apart(&mut items);
        Ok(ParsedFeed {
            items,
            // Some feeds give their own address as the site's.
            site: main_link(&feed.links, url).filter(|site| site != url),
            title: channel.title,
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
    /// IDs that more than one item has.
    repeated: HashSet<String>,
    feed: &'a Feed,
}

impl Channel<'_> {
    fn item(&self, entry: Entry) -> ParsedItem {
        let own_link = main_link(&entry.links, self.url);
        let link = own_link.clone().or_else(|| self.link_in_id(&entry.id));
        let page = link.as_ref().unwrap_or(self.url);
        let mut base = entry
            .base
            .as_deref()
            .and_then(|base| web_link(page, base))
            .unwrap_or_else(|| page.clone());
        if base.as_str().len() > MAX_BASE
            && let Ok(root) = base.join("/")
        {
            base = root;
        }

        let to_blocks = |html: Option<Cow<str>>| html.map_or(vec![], |html| blocks(&html, &base));
        let mut summary = to_blocks(entry.summary.as_ref().map(|text| match self.is_rss() {
            true => Cow::from(&text.content),
            false => html(text),
        }));
        let content = to_blocks(self.content(&entry));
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
        let end = text.trim_end_matches(']');
        let is_cut = end.ends_with('…') || end.ends_with("...");
        let is_excerpt = is_cut || (!has_content && metadata.word_count < MIN_WORDS);
        if !has_content && !is_excerpt {
            // It is the article itself.
            metadata.description = None;
        }

        ParsedItem {
            key: self.key(&entry, own_link.as_ref(), text),
            link,
            metadata,
            raw_tags: entry.categories.into_iter().map(|tag| tag.term).collect(),
            blocks: if has_content { content } else { summary },
            is_excerpt,
        }
    }

    /// The address in an RSS item's `guid`, unless the feed says that it is none.
    fn link_in_id(&self, id: &str) -> Option<Url> {
        // Joined to the feed's address, any text would be a link.
        let is_address = self.is_rss() && !id.starts_with(NOT_AN_ADDRESS) && Url::parse(id).is_ok();
        is_address.then(|| web_link(self.url, id))?
    }

    /// The item's ID, or else its link, or else what is least likely to change. An ID that other
    /// items have too needs the rest as well.
    fn key(&self, entry: &Entry, link: Option<&Url>, text: &str) -> String {
        let id = id(entry);
        let is_repeated = self.repeated.contains(id);
        let rest = || match link {
            Some(link) => without_tracking(link).into(),
            None => {
                let title = entry.title.as_ref().map(|title| title.content.as_str());
                let date = entry.published.as_ref().map(ZonedDateTime::timestamp);
                let date = date.map_or(String::new(), |date| date.to_string());
                let start: String = title.unwrap_or(text).chars().take(200).collect();
                format!("{date} {start}")
            }
        };
        let key = match (id, is_repeated) {
            ("", _) => rest(),
            (id, true) => format!("{id} {}", rest()),
            (id, false) => id.to_string(),
        };
        limited(key)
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

/// Adds the date and the title to keys that several items have, such as the episodes of a podcast
/// that all link to one page.
fn tell_apart(items: &mut [ParsedItem]) {
    let mut counts = HashMap::new();
    for item in &*items {
        *counts.entry(item.key.clone()).or_insert(0) += 1;
    }
    for item in items.iter_mut().filter(|item| counts[&item.key] > 1) {
        let Metadata {
            title, published, ..
        } = &item.metadata;
        let date = published.as_ref().map(|date| date.value.at.to_string());
        let title = title.as_ref().map(|title| title.value.as_str());
        let (date, title) = (date.unwrap_or_default(), title.unwrap_or_default());
        item.key = limited(format!("{} {date} {title}", item.key));
    }
}

fn limited(key: String) -> String {
    if key.len() <= MAX_KEY {
        return key;
    }
    let hash = format!(" {:016x}", fnv1a(key.as_bytes()));
    start_of(&key, MAX_KEY - hash.len()).to_string() + &hash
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
        .find_map(|link| web_link(base, &link.href))
}

fn names(people: &[Person], base: &Url) -> Vec<String> {
    let names = people.iter().filter_map(|person| person.name.as_deref());
    names
        .take(MAX_AUTHORS)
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

/// Reads a date, forgiving mistakes that are common in feeds. The unknown time zone marks a date
/// without an offset, because `feed-rs` passes on nothing else.
fn feed_date(text: &str) -> Option<ZonedDateTime> {
    let text = text.trim();
    if text.len() > MAX_DATE {
        return None;
    }
    // The day of the week is often wrong or written in full.
    let text = text.split_once(", ").map_or(text, |(_, date)| date);
    if let Ok(at) = text.parse::<Timestamp>() {
        return Some(at.to_zoned_datetime(TimeZone::UTC));
    }
    // As in `10:00:00 +0100 (CET)`.
    let text = text.split_once('(').map_or(text, |(date, _)| date).trim();
    let (local, zone) = text
        .rsplit_once(' ')
        .and_then(|(local, name)| Some((local, zone(name)?)))
        .unwrap_or((text, None));
    let local = local_date(local)?;
    let at = zone.unwrap_or(Offset::UTC).to_timestamp(local).ok()?;
    let mark = match zone {
        Some(_) => TimeZone::UTC,
        None => TimeZone::unknown(),
    };
    Some(at.to_zoned_datetime(mark))
}

/// The last word of a date as a time zone, if it is one. Names that the RSS standard does not have,
/// such as `CET`, give `Some(None)`.
fn zone(name: &str) -> Option<Option<Offset>> {
    if name.starts_with(['+', '-']) {
        let zone = temporal::DateTimeParser::new().parse_time_zone(name);
        return Some(zone.and_then(|zone| zone.to_fixed_offset()).ok());
    }
    let hours = match name {
        "Z" | "UT" | "UTC" | "GMT" => 0,
        "EDT" => -4,
        "EST" | "CDT" => -5,
        "CST" | "MDT" => -6,
        "MST" | "PDT" => -7,
        "PST" => -8,
        _ => {
            let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic());
            return is_name.then_some(None);
        }
    };
    Some(Some(Offset::constant(hours)))
}

/// A date without a time zone, as in `2026-12-27 10:00:00`, `27 Dec 2026 10:00` or
/// `27 December 2026`.
fn local_date(text: &str) -> Option<civil::DateTime> {
    if let Ok(date) = text.parse() {
        return Some(date);
    }
    let words = text.split_whitespace().map(|word| {
        let is_long_name = word.len() > 3 && word.bytes().all(|c| c.is_ascii_alphabetic());
        if is_long_name { &word[..3] } else { word }
    });
    let text = words.collect::<Vec<_>>().join(" ");
    let parser = rfc2822::DateTimeParser::new();
    [" +0000", " 00:00:00 +0000"].iter().find_map(|end| {
        let at = parser.parse_timestamp(format!("{text}{end}")).ok()?;
        Some(Offset::UTC.to_datetime(at))
    })
}

/// Undoes the mark that `feed_date` makes.
fn article_date(date: &ZonedDateTime) -> ArticleDate {
    ArticleDate {
        at: date.timestamp(),
        exact: !date.time_zone().is_unknown(),
    }
}
