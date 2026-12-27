//! Reads a JSON Feed within limits. `feed-rs` has none, copies the feed's authors into every item, and
//! refuses the whole feed for one value of the wrong type.

use std::fmt;
use std::marker::PhantomData;

use serde::de::value::{MapAccessDeserializer, StrDeserializer};
use serde::de::{Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use super::SourceError;
use super::trim::MAX_ITEMS;

/// The fields of a JSON Feed that are used. Reading only these, with their types, limits the memory
/// that a hostile feed can take. `feed_url` is not here because `feed-rs` would give it as a link
/// like that of the site.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct JsonFeed {
    version: JsonText,
    title: JsonText,
    home_page_url: JsonText,
    language: JsonText,
    #[serde(skip_serializing)]
    author: FirstOf<JsonAuthor>,
    #[serde(skip_serializing)]
    authors: FirstOf<JsonAuthor>,
    items: FirstOf<JsonItem>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct JsonItem {
    id: JsonText,
    url: JsonText,
    external_url: JsonText,
    title: JsonText,
    content_html: JsonText,
    content_text: JsonText,
    summary: JsonText,
    image: JsonText,
    banner_image: JsonText,
    date_published: JsonText,
    date_modified: JsonText,
    #[serde(skip_serializing)]
    author: FirstOf<JsonAuthor>,
    authors: FirstOf<JsonAuthor>,
    tags: FirstOf<JsonText>,
}

/// A JSON Feed within the limits, and the names of the feed's authors, which are taken out of it.
pub(super) fn trim_json(json: &str) -> Result<(String, Vec<String>), SourceError> {
    const VERSION: &str = "https://jsonfeed.org/version/";
    let mut feed: JsonFeed =
        serde_json::from_str(json).map_err(|_| match json.contains(VERSION) {
            true => SourceError::Malformed,
            false => SourceError::NotAFeed,
        })?;
    let version = feed.version.0.as_deref();
    if !version.is_some_and(|version| version.starts_with(VERSION)) {
        return Err(SourceError::NotAFeed);
    }
    // `feed-rs` requires one.
    feed.title.0.get_or_insert_default();
    for item in &mut feed.items.values {
        item.authors.values.append(&mut item.author.values);
        let tags = &mut item.tags;
        // Text may hold a list separated by commas, as on pages.
        if tags.is_text
            && let Some(JsonText(Some(list))) = tags.values.pop()
        {
            let list = list.split(',').take(MAX_ITEMS);
            tags.values = list.map(|tag| JsonText(Some(tag.trim().into()))).collect();
        }
        tags.values.retain(|tag| tag.0.is_some());
    }
    let trimmed = serde_json::to_string(&feed).map_err(|_| SourceError::Malformed)?;
    let names = feed.author.values.into_iter().chain(feed.authors.values);
    Ok((trimmed, names.filter_map(|author| author.name.0).collect()))
}

/// Text, or a number as text. Anything else counts as missing.
#[derive(Default, Serialize)]
struct JsonText(Option<String>);

impl<'de> Deserialize<'de> for JsonText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(TextVisitor).map(JsonText)
    }
}

struct TextVisitor;

impl<'de> Visitor<'de> for TextVisitor {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("text")
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok(Some(text.to_string()))
    }

    fn visit_i64<E>(self, number: i64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_u64<E>(self, number: u64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_f64<E>(self, number: f64) -> Result<Self::Value, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        while fields.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
}

#[derive(Default, Serialize)]
struct JsonAuthor {
    name: JsonText,
}

impl<'de> Deserialize<'de> for JsonAuthor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(AuthorVisitor)
    }
}

/// Reads an object with a name, or only the name.
struct AuthorVisitor;

impl<'de> Visitor<'de> for AuthorVisitor {
    type Value = JsonAuthor;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an author")
    }

    fn visit_str<E>(self, name: &str) -> Result<JsonAuthor, E> {
        let name = JsonText(Some(name.to_string()));
        Ok(JsonAuthor { name })
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<JsonAuthor, A::Error> {
        let mut author = JsonAuthor::default();
        while let Some(field) = fields.next_key::<String>()? {
            match field.as_str() {
                "name" => author.name = fields.next_value()?,
                _ => drop(fields.next_value::<IgnoredAny>()?),
            }
        }
        Ok(author)
    }
}

/// The first 500 values of a list, or one value without a list. The rest never takes memory.
#[derive(Serialize)]
#[serde(transparent)]
struct FirstOf<T> {
    values: Vec<T>,
    /// Whether it was written as text and not as a list.
    #[serde(skip)]
    is_text: bool,
}

impl<T> Default for FirstOf<T> {
    fn default() -> Self {
        FirstOf {
            values: vec![],
            is_text: false,
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FirstOf<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FirstOfVisitor(PhantomData))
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
            && let Some(value) = list.next_element::<Option<T>>()?
        {
            values.extend(value);
        }
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(FirstOf {
            values,
            is_text: false,
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, fields: A) -> Result<Self::Value, A::Error> {
        let value = T::deserialize(MapAccessDeserializer::new(fields))?;
        Ok(FirstOf {
            values: vec![value],
            is_text: false,
        })
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
        let value = T::deserialize(StrDeserializer::new(text))?;
        Ok(FirstOf {
            values: vec![value],
            is_text: true,
        })
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(FirstOf::default())
    }
}
