//! Reads a JSON Feed within limits. `feed-rs` has none, copies the feed's authors into every item, and
//! refuses the whole feed for one value of the wrong type.

use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, Error, IgnoredAny, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::SourceError;
use super::trim::{MAX_AUTHORS_READ, MAX_ITEMS};

/// Files read of one item, as many as of one in XML.
const MAX_FILES: usize = 100;

/// The fields of a JSON Feed that are used. Reading only these, with their types, limits the memory
/// that a hostile feed can take. `feed_url` is not here because `feed-rs` would give it as a link
/// like that of the site.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct JsonFeed {
    version: JsonText,
    title: JsonText,
    home_page_url: JsonText,
    icon: JsonText,
    favicon: JsonText,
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

/// A file of an item. The type and the length are as they are written.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct JsonFile {
    pub url: JsonText,
    pub mime_type: JsonText,
    pub duration_in_seconds: JsonText,
}

/// The files of each item. They are read by themselves, so that a mistake in them costs no text.
#[derive(Default, Deserialize)]
#[serde(default)]
struct JsonFiles {
    items: FirstOf<ItemFiles>,
}

/// The first files of an item. When one is no object, the item has none. The last of several lists
/// counts, as for most readers of JSON.
#[derive(Default)]
struct ItemFiles(Vec<JsonFile>);

impl<'de> Deserialize<'de> for ItemFiles {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ItemFilesVisitor)
    }
}

struct ItemFilesVisitor;

impl<'de> Visitor<'de> for ItemFilesVisitor {
    type Value = ItemFiles;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an item")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let mut files = FirstOf::<JsonFile>::default();
        while let Some(name) = fields.next_key::<String>()? {
            if name == "attachments" {
                let written: &RawValue = fields.next_value()?;
                files = serde_json::from_str(written.get()).unwrap_or_default();
                files.values.truncate(MAX_FILES);
            } else {
                fields.next_value::<IgnoredAny>()?;
            }
        }
        Ok(ItemFiles(files.values))
    }
}

/// A JSON Feed within the limits, and what `feed-rs` would lose or mix up.
pub(super) struct TrimmedJson {
    pub json: String,
    /// The names of the feed's authors.
    pub authors: Vec<String>,
    /// The files of each item.
    pub files: Vec<Vec<JsonFile>>,
}

pub(super) fn trim_json(json: &str) -> Result<TrimmedJson, SourceError> {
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
        item.authors.values.truncate(MAX_AUTHORS_READ);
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
    let files: JsonFiles = serde_json::from_str(json).unwrap_or_default();
    Ok(TrimmedJson {
        json: trimmed,
        authors: names.filter_map(|author| author.name.0).collect(),
        files: files.items.values.into_iter().map(|item| item.0).collect(),
    })
}

/// Text, or a number as text. Anything else counts as missing.
#[derive(Default, Serialize)]
pub(super) struct JsonText(pub Option<String>);

impl<'de> Deserialize<'de> for JsonText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let visitor = TextVisitor { field: None };
        deserializer.deserialize_any(visitor).map(JsonText)
    }
}

/// An object with a name, or only the name.
#[derive(Default, Serialize)]
struct JsonAuthor {
    name: JsonText,
}

impl<'de> Deserialize<'de> for JsonAuthor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let field = Some("name");
        let name = deserializer.deserialize_any(TextVisitor { field })?;
        let name = JsonText(name);
        Ok(JsonAuthor { name })
    }
}

struct TextVisitor {
    /// The field to read from an object.
    field: Option<&'static str>,
}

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
        // Unlike `to_string`, this does not write 1e308 with all its zeros.
        Ok(Some(format!("{number:?}")))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> Result<Self::Value, A::Error> {
        IgnoredAny.visit_seq(list)?;
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let mut text = None;
        while let Some(name) = fields.next_key::<String>()? {
            if self.field == Some(name.as_str()) {
                text = fields.next_value::<JsonText>()?.0;
            } else {
                fields.next_value::<IgnoredAny>()?;
            }
        }
        Ok(text)
    }
}

/// The first 500 values of a list, or one value without a list. The rest never takes memory.
#[derive(Default, Serialize)]
#[serde(transparent)]
struct FirstOf<T> {
    values: Vec<T>,
    /// Whether it was written as text and not as a list.
    #[serde(skip)]
    is_text: bool,
}

impl<T> FirstOf<T> {
    fn one<'de, D: Deserializer<'de>>(value: D, is_text: bool) -> Result<Self, D::Error>
    where
        T: Deserialize<'de>,
    {
        let values = vec![T::deserialize(value)?];
        Ok(FirstOf { values, is_text })
    }
}

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for FirstOf<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FirstOfVisitor(PhantomData))
    }
}

struct FirstOfVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de> + Default> Visitor<'de> for FirstOfVisitor<T> {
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
        IgnoredAny.visit_seq(list)?;
        let is_text = false;
        Ok(FirstOf { values, is_text })
    }

    fn visit_map<A: MapAccess<'de>>(self, fields: A) -> Result<Self::Value, A::Error> {
        FirstOf::one(MapAccessDeserializer::new(fields), false)
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
        FirstOf::one(text.into_deserializer(), true)
    }

    fn visit_i64<E: Error>(self, number: i64) -> Result<Self::Value, E> {
        FirstOf::one(number.into_deserializer(), false)
    }

    fn visit_u64<E: Error>(self, number: u64) -> Result<Self::Value, E> {
        FirstOf::one(number.into_deserializer(), false)
    }

    fn visit_f64<E: Error>(self, number: f64) -> Result<Self::Value, E> {
        FirstOf::one(number.into_deserializer(), false)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(FirstOf::default())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(FirstOf::default())
    }
}
