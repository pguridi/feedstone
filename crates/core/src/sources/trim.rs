//! Makes a feed safe for `feed-rs`, which has no limits of its own: it reads every item, copies the
//! authors of a JSON Feed into each one and an item's media text into each media group, compares
//! every file in an item with all others, and reads nested categories with recursion.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use super::SourceError;

const MAX_ITEMS: usize = 500;
/// Media groups in one item.
const MAX_GROUPS: usize = 16;
/// Enclosures and media files in one item.
const MAX_FILES: usize = 500;
/// Podcasts use two levels. `feed-rs` overflows the stack somewhere below 5,000.
const MAX_CATEGORIES: usize = 16;

/// The feed without items, groups and files above their limits, comments, document type and processing instructions.
///
/// Leaving those out also means that `feed-rs` cannot read them differently from this function, and
/// that it sees no entities and no declared encoding. The text is UTF-8 whatever it declares.
pub(super) fn trim_xml(xml: &str) -> Result<String, SourceError> {
    let mut out = String::with_capacity(xml.len());
    // For each open element, whether it is a category.
    let mut open: Vec<bool> = Vec::new();
    let mut categories = 0;
    // `groups` and `files` count within one item.
    let (mut items, mut groups, mut files) = (0, 0, 0);
    // How many elements are open where an item starts.
    let mut item_depth = 1;
    // How many elements were open when the part being left out started.
    let mut skipping: Option<usize> = None;
    let mut is_feed = false;

    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let (text, markup) = rest.split_at(start);
        if is_feed && skipping.is_none() {
            out.push_str(text);
        }
        let error = match is_feed {
            true => SourceError::Malformed,
            false => SourceError::NotAFeed,
        };
        let length = markup_length(markup).ok_or(error)?;
        let (markup, after) = markup.split_at(length);
        rest = after;

        let is_cdata = markup.starts_with("<![");
        if markup.starts_with("<?") || (markup.starts_with("<!") && !is_cdata) {
            continue;
        }
        let mut keep = skipping.is_none();
        if markup.starts_with("</") {
            if open.pop().ok_or(error)? {
                categories -= 1;
            }
            if skipping == Some(open.len()) {
                skipping = None;
            }
        } else if !is_cdata {
            let name = local_name(markup);
            if !is_feed {
                if !matches!(name, "rss" | "feed" | "RDF") {
                    return Err(SourceError::NotAFeed);
                }
                is_feed = true;
                item_depth = if name == "rss" { 2 } else { 1 };
            }
            let is_empty = markup.ends_with("/>");
            let is_too_many = match name {
                "item" | "entry" if open.len() == item_depth => {
                    items += 1;
                    (groups, files) = (0, 0);
                    items > MAX_ITEMS
                }
                "group" => {
                    groups += 1;
                    groups > MAX_GROUPS
                }
                "enclosure" | "content" => {
                    files += 1;
                    files > MAX_FILES
                }
                _ => false,
            };
            if keep && is_too_many {
                keep = false;
                skipping = (!is_empty).then_some(open.len());
            }
            if !is_empty {
                let is_category = name == "category";
                open.push(is_category);
                categories += usize::from(is_category);
                if categories > MAX_CATEGORIES {
                    return Err(SourceError::Malformed);
                }
            }
        }
        if keep && is_feed {
            out.push_str(markup);
        }
    }
    match is_feed {
        true => Ok(out),
        false => Err(SourceError::NotAFeed),
    }
}

/// The length of the tag, comment or other markup at the start of a text, as `quick-xml` reads it.
fn markup_length(markup: &str) -> Option<usize> {
    let until = |from: usize, end: &str| {
        let found = markup.get(from..)?.find(end)?;
        Some(from + found + end.len())
    };
    if markup.starts_with("<!--") {
        until(4, "-->")
    } else if markup.starts_with("<![CDATA[") {
        until(9, "]]>")
    } else if markup.starts_with("<?") {
        until(2, "?>")
    } else if markup.starts_with("</") {
        until(2, ">")
    } else if markup.starts_with("<!") {
        doctype_length(markup)
    } else {
        let mut quote = None;
        let end = markup.bytes().position(|c| {
            match (quote, c) {
                (None, b'>') => return true,
                (None, b'"' | b'\'') => quote = Some(c),
                (Some(open), c) if open == c => quote = None,
                _ => {}
            }
            false
        });
        end.map(|end| end + 1)
    }
}

/// A document type may hold declarations with brackets and quotes of their own.
fn doctype_length(markup: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    let end = markup.bytes().position(|c| {
        match (quote, c) {
            (None, b'<') => depth += 1,
            (None, b'>') => depth -= 1,
            (None, b'"' | b'\'') => quote = Some(c),
            (Some(open), c) if open == c => quote = None,
            _ => {}
        }
        depth == 0
    });
    end.map(|end| end + 1)
}

/// The name of a start tag without its prefix.
fn local_name(tag: &str) -> &str {
    let name = tag[1..]
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .next();
    name.and_then(|name| name.rsplit(':').next())
        .unwrap_or_default()
}

/// The fields of a JSON Feed that are used. Reading only these, with their types, limits the memory
/// that a hostile feed can take. `feed_url` is not here because `feed-rs` would give it as a link
/// like that of the site.
#[derive(Deserialize, Serialize)]
struct JsonFeed {
    version: Option<String>,
    #[serde(default)]
    title: String,
    home_page_url: Option<String>,
    language: Option<String>,
    #[serde(skip_serializing)]
    author: Option<JsonAuthor>,
    #[serde(skip_serializing)]
    authors: Option<FirstOf<JsonAuthor>>,
    items: Option<FirstOf<JsonItem>>,
}

#[derive(Deserialize, Serialize)]
struct JsonAuthor {
    name: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct JsonItem {
    id: Option<JsonId>,
    url: Option<String>,
    external_url: Option<String>,
    title: Option<String>,
    content_html: Option<String>,
    content_text: Option<String>,
    summary: Option<String>,
    image: Option<String>,
    banner_image: Option<String>,
    date_published: Option<String>,
    date_modified: Option<String>,
    author: Option<JsonAuthor>,
    authors: Option<FirstOf<JsonAuthor>>,
    tags: Option<FirstOf<String>>,
}

/// A JSON Feed within the limits, and the names of the feed's authors, which are taken out of it.
pub(super) fn trim_json(json: &str) -> Result<(String, Vec<String>), SourceError> {
    const VERSION: &str = "https://jsonfeed.org/version/";
    let feed: JsonFeed = serde_json::from_str(json).map_err(|_| match json.contains(VERSION) {
        true => SourceError::Malformed,
        false => SourceError::NotAFeed,
    })?;
    let version = feed.version.as_deref();
    if !version.is_some_and(|version| version.starts_with(VERSION)) {
        return Err(SourceError::NotAFeed);
    }
    let trimmed = serde_json::to_string(&feed).map_err(|_| SourceError::Malformed)?;
    let authors = feed.authors.map_or(vec![], |authors| authors.0);
    let names = feed.author.into_iter().chain(authors);
    Ok((trimmed, names.filter_map(|author| author.name).collect()))
}

/// The first 500 values of a list. The rest never takes memory.
#[derive(Serialize)]
struct FirstOf<T>(Vec<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FirstOf<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(FirstOfVisitor(PhantomData))
    }
}

struct FirstOfVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for FirstOfVisitor<T> {
    type Value = FirstOf<T>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while values.len() < MAX_ITEMS
            && let Some(value) = list.next_element()?
        {
            values.push(value);
        }
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(FirstOf(values))
    }
}

/// An item's ID, which some feeds write as a number.
#[derive(Serialize)]
struct JsonId(String);

impl<'de> Deserialize<'de> for JsonId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonIdVisitor).map(JsonId)
    }
}

struct JsonIdVisitor;

impl Visitor<'_> for JsonIdVisitor {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("text or a number")
    }

    fn visit_str<E>(self, id: &str) -> Result<String, E> {
        Ok(id.to_string())
    }

    fn visit_i64<E>(self, id: i64) -> Result<String, E> {
        Ok(id.to_string())
    }

    fn visit_u64<E>(self, id: u64) -> Result<String, E> {
        Ok(id.to_string())
    }

    fn visit_f64<E>(self, id: f64) -> Result<String, E> {
        Ok(id.to_string())
    }
}
