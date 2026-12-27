//! Makes a feed safe for `feed-rs`, which has no limits of its own: it reads every item, copies the
//! authors of a JSON Feed into each one, and reads nested categories with recursion.

use std::fmt;

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::SourceError;

const MAX_ITEMS: usize = 500;
/// Podcasts use two levels. `feed-rs` overflows the stack somewhere below 5,000.
const MAX_CATEGORIES: usize = 16;

/// The feed without items after the first 500, comments, document type and processing instructions.
///
/// Leaving those out also means that `feed-rs` cannot read them differently from this function, and
/// that it sees no entities and no declared encoding. The text is UTF-8 whatever it declares.
pub(super) fn trim_xml(xml: &str) -> Result<String, SourceError> {
    let mut out = String::with_capacity(xml.len());
    // For each open element, whether it is a category.
    let mut open: Vec<bool> = Vec::new();
    let mut categories = 0;
    let mut items = 0;
    // How many elements were open when the item being left out started.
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
            }
            let is_empty = markup.ends_with("/>");
            if keep && open.len() <= 2 && matches!(name, "item" | "entry") {
                items += 1;
                if items > MAX_ITEMS {
                    keep = false;
                    skipping = (!is_empty).then_some(open.len());
                }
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

/// A JSON Feed with at most 500 values in each list, and the names of the feed's authors, which are
/// taken out of it.
pub(super) fn trim_json(json: &str) -> Result<(String, Vec<String>), SourceError> {
    const VERSION: &str = "https://jsonfeed.org/version/";
    let Ok(Capped(Value::Object(mut feed))) = serde_json::from_str(json) else {
        return Err(match json.contains(VERSION) {
            true => SourceError::Malformed,
            false => SourceError::NotAFeed,
        });
    };
    let version = feed.get("version").and_then(Value::as_str);
    if !version.is_some_and(|version| version.starts_with(VERSION)) {
        return Err(SourceError::NotAFeed);
    }
    let authors = match (feed.remove("authors"), feed.remove("author")) {
        (Some(Value::Array(authors)), _) => authors,
        (_, author) => author.into_iter().collect(),
    };
    let names = authors
        .iter()
        .filter_map(|author| author.get("name")?.as_str())
        .map(String::from)
        .collect();
    Ok((Value::Object(feed).to_string(), names))
}

/// JSON whose lists were cut while reading, so the rest never takes memory.
struct Capped(Value);

impl<'de> Deserialize<'de> for Capped {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(CappedVisitor).map(Capped)
    }
}

struct CappedVisitor;

impl<'de> Visitor<'de> for CappedVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while values.len() < MAX_ITEMS {
            let Some(Capped(value)) = list.next_element()? else {
                return Ok(Value::Array(values));
            };
            values.push(value);
        }
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some((key, Capped(value))) = fields.next_entry()? {
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }
}
