//! RSS, Atom and JSON Feed.

use std::borrow::Cow;

use feed_rs::model::{Entry, Feed, FeedType, Link, MediaObject, Person, Text};
use feed_rs::parser::Builder;
use jiff::{Timestamp, ZonedDateTime, civil, fmt::rfc2822, tz::TimeZone};
use url::Url;

use super::trim::{trim_json, trim_xml};
use super::{ParsedFeed, ParsedItem, Source, SourceError, is_web, web_link};
use crate::blocks::plain_text;
use crate::extract::convert::convert_html;
use crate::extract::metadata::{ArticleDate, FeedValues, feed_metadata, without_tracking};
use crate::fetch::{Request, Response};

const MAX_BYTES: usize = 10_000_000;
/// A description with fewer words is taken for an excerpt. If it was the whole post after all, the
/// page has no more to offer and nothing is lost.
const MIN_WORDS: u32 = 150;
/// Longest address that relative links in content are resolved against, in bytes. Every such link
/// repeats it.
const MAX_BASE: usize = 500;
/// Longest text read as a date, in bytes.
const MAX_DATE: usize = 100;

/// Any address that answers with a feed.
pub struct FeedSource;

impl Source for FeedSource {
    fn id(&self) -> &'static str {
        "feed"
    }

    fn recognises(&self, link: &Url) -> bool {
        is_web(link)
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
        let (body, json_authors) = match body.starts_with('{') {
            true => trim_json(body)?,
            false => (trim_xml(body)?, vec![]),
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

        let entries = std::mem::take(&mut feed.entries);
        // Checked here once, because a feed can have very many authors and every item gets them.
        let shared = FeedValues {
            title: feed
                .title
                .as_ref()
                .map(|title| title_text(title, &feed, url)),
            // Items of an Atom feed without an author have the feed's. RSS has no such rule.
            authors: match feed.feed_type {
                FeedType::Atom => names(&feed.authors),
                _ => json_authors,
            },
            ..FeedValues::default()
        };
        let shared = feed_metadata(shared, url, "");
        let channel = Channel {
            url,
            title: shared.title.map_or(String::new(), |title| title.value),
            authors: shared.authors.map_or(vec![], |authors| authors.value),
            feed: &feed,
        };
        let items = entries.into_iter().map(|entry| channel.item(entry));
        Ok(ParsedFeed {
            items: items.collect(),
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
    feed: &'a Feed,
}

impl Channel<'_> {
    fn item(&self, entry: Entry) -> ParsedItem {
        let link = main_link(&entry.links, self.url);
        let page = link.as_ref().unwrap_or(self.url);
        let base = entry.base.as_deref().and_then(|base| web_link(page, base));
        let base = base.as_ref().unwrap_or(page);
        let root = base.join("/").ok();
        let base = root
            .as_ref()
            .filter(|_| base.as_str().len() > MAX_BASE)
            .unwrap_or(base);

        let to_blocks =
            |html: Option<Cow<str>>| html.map_or(vec![], |html| convert_html(&html, base));
        let summary = to_blocks(entry.summary.as_ref().map(|text| match self.is_rss() {
            true => Cow::from(&text.content),
            false => html(text),
        }));
        let summary_text = plain_text(&summary);
        let content = to_blocks(self.content(&entry));
        let has_content = !content.is_empty();
        let (blocks, text) = match has_content {
            true => {
                let text = plain_text(&content);
                (content, text)
            }
            false => (summary, summary_text.clone()),
        };

        let published = entry.published.as_ref().map(article_date);
        let updated = entry.updated.as_ref().map(article_date);
        let mut authors = names(&entry.authors);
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
                description: Some(summary_text),
                image: image(&entry.media),
                language: entry.language.as_deref().or(self.feed.language.as_deref()),
                site_name: Some(&self.title),
            },
            self.url,
            &text,
        );
        let is_cut = text.trim_end_matches(']').ends_with('…')
            || text.trim_end_matches(']').ends_with("...");
        let is_excerpt = is_cut || (!has_content && metadata.word_count < MIN_WORDS);
        if !has_content && !is_excerpt {
            // It is the article itself.
            metadata.description = None;
        }

        ParsedItem {
            key: key(&entry, link.as_ref(), &text),
            link,
            metadata,
            raw_tags: entry.categories.into_iter().map(|tag| tag.term).collect(),
            blocks,
            is_excerpt,
        }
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
    plain_text(&convert_html(&html, url))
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

fn names(people: &[Person]) -> Vec<String> {
    people
        .iter()
        .filter_map(|person| person.name.clone())
        .collect()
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

/// The item's ID, or else its link, or else what is least likely to change.
fn key(entry: &Entry, link: Option<&Url>, text: &str) -> String {
    let id = entry.id.trim();
    if !id.is_empty() {
        return id.to_string();
    }
    if let Some(link) = link {
        return without_tracking(link).into();
    }
    let title = entry.title.as_ref().map(|title| title.content.as_str());
    let date = entry.published.as_ref().map(ZonedDateTime::timestamp);
    let date = date.map_or(String::new(), |date| date.to_string());
    let start: String = title.unwrap_or(text).chars().take(200).collect();
    format!("{date} {start}")
}

/// Reads a date, forgiving mistakes that are common in feeds. The unknown time zone marks a date
/// without an offset, because `feed-rs` passes on nothing else.
fn feed_date(text: &str) -> Option<ZonedDateTime> {
    let text = text.trim();
    if text.len() > MAX_DATE {
        return None;
    }
    let exact = |text: &str| {
        text.parse::<Timestamp>()
            .or_else(|_| rfc2822::DateTimeParser::new().parse_timestamp(text))
            .ok()
    };
    // The day of the week is often wrong or written in full.
    let date = text.split_once(", ").map_or(text, |(_, date)| date);
    let date = match date.strip_suffix(" UTC").or(date.strip_suffix(" Z")) {
        Some(date) => format!("{date} +0000"),
        None => date.to_string(),
    };
    if let Some(at) = exact(&date) {
        return Some(at.to_zoned_datetime(TimeZone::UTC));
    }
    let local = date.parse::<civil::DateTime>().ok();
    let at = local
        .and_then(|local| TimeZone::UTC.to_timestamp(local).ok())
        .or_else(|| exact(&format!("{date} +0000")))?;
    Some(at.to_zoned_datetime(TimeZone::unknown()))
}

/// Undoes the mark that `feed_date` makes.
fn article_date(date: &ZonedDateTime) -> ArticleDate {
    ArticleDate {
        at: date.timestamp(),
        exact: !date.time_zone().is_unknown(),
    }
}
