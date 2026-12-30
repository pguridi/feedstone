//! What an answer has to look like, and the check that it does.

use std::collections::HashSet;
use std::fmt;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value, json};

use crate::extract::metadata::{MAX_VALUE, plain};

/// The limits of OpenAI, which are the lowest that somebody wrote down.
const MAX_LEVELS: usize = 10;
const MAX_FIELDS: usize = 5_000;
const MAX_VALUES: usize = 1_000;
/// With more values than this, a list has a limit for all its characters together.
const MANY_VALUES: usize = 250;
const MAX_CHARS_OF_MANY: usize = 15_000;
const MAX_CHARS: usize = 120_000;
/// The longest text that [`plain`] reads whole, in characters of four bytes.
const MAX_TEXT: usize = MAX_VALUE / 4;

/// The form of an answer. Every field is required, and no other may come.
#[derive(Clone, Debug)]
pub enum Schema {
    Object(Vec<(&'static str, Schema)>),
    /// What comes twice counts once.
    List {
        of: Box<Schema>,
        max: usize,
    },
    /// Compared without capitals, because Anthropic may change them. The answer gets our spelling.
    OneOf(Vec<&'static str>),
    /// One line. What is invisible is taken out of it.
    Text {
        max_chars: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the answer does not fit the schema")]
pub struct DoesNotFit;

impl Schema {
    /// What the provider gets. The largest numbers and lengths are not in it, because Anthropic refuses
    /// some of them: only [`Schema::read`] checks those.
    pub fn json(&self) -> Value {
        self.written(false)
    }

    /// The same with those numbers and lengths. It tells two schemas apart.
    pub(super) fn with_limits(&self) -> Value {
        self.written(true)
    }

    fn written(&self, has_limits: bool) -> Value {
        let limited = |mut json: Value, name: &str, limit: &usize| {
            if has_limits {
                json[name] = json!(limit);
            }
            json
        };
        match self {
            Schema::Object(fields) => {
                let names: Vec<_> = fields.iter().map(|(name, _)| *name).collect();
                let properties = fields
                    .iter()
                    .map(|(name, of)| (name.to_string(), of.written(has_limits)));
                json!({
                    "type": "object",
                    "properties": properties.collect::<Map<_, _>>(),
                    "required": names,
                    "additionalProperties": false,
                })
            }
            Schema::List { of, max } => {
                let json = json!({"type": "array", "items": of.written(has_limits)});
                limited(json, "maxItems", max)
            }
            Schema::OneOf(values) => json!({"type": "string", "enum": values}),
            Schema::Text { max_chars } => {
                limited(json!({"type": "string"}), "maxLength", max_chars)
            }
        }
    }

    /// Reads an answer, whatever the provider promised about it.
    pub fn read<T: DeserializeOwned>(&self, answer: &str) -> Result<T, DoesNotFit> {
        let value = strict(answer.as_bytes()).and_then(|value| self.fitting(value));
        serde_json::from_value(value.ok_or(DoesNotFit)?).map_err(|_| DoesNotFit)
    }

    fn fitting(&self, value: Value) -> Option<Value> {
        match (self, value) {
            (Schema::Object(fields), Value::Object(mut given)) => {
                let fit = |(name, of): &(&str, Schema)| {
                    Some((name.to_string(), of.fitting(given.remove(*name)?)?))
                };
                let fitting = fields.iter().map(fit).collect::<Option<_>>()?;
                given.is_empty().then_some(Value::Object(fitting))
            }
            (Schema::List { of, max }, Value::Array(list)) if list.len() <= *max => {
                let fitting = list.into_iter().map(|value| of.fitting(value));
                let mut fitting = fitting.collect::<Option<Vec<_>>>()?;
                let mut seen = HashSet::new();
                fitting.retain(|value| seen.insert(value.to_string()));
                Some(Value::Array(fitting))
            }
            (Schema::OneOf(values), Value::String(given)) => {
                let given = given.to_lowercase();
                let ours = values.iter().find(|value| value.to_lowercase() == given)?;
                Some(Value::from(*ours))
            }
            (Schema::Text { max_chars }, Value::String(text)) => {
                let fits = text.chars().count() <= *max_chars;
                fits.then(|| plain(&text, *max_chars).unwrap_or_default().into())
            }
            _ => None,
        }
    }

    /// The first written limit of a provider that the schema breaks. A test asks this for every schema
    /// of the app.
    pub fn broken_limit(&self) -> Option<&'static str> {
        if !matches!(self, Schema::Object(_)) {
            return Some("the outermost is not an object");
        }
        let mut size = Size::default();
        if let Some(broken) = size.add(self, 1) {
            return Some(broken);
        }
        [
            (size.fields > MAX_FIELDS, "too many fields"),
            (size.values > MAX_VALUES, "too many values"),
            (size.chars > MAX_CHARS, "too many characters"),
        ]
        .into_iter()
        .find_map(|(is_broken, limit)| is_broken.then_some(limit))
    }
}

/// What the parts of a schema have together.
#[derive(Default)]
struct Size {
    fields: usize,
    values: usize,
    chars: usize,
}

impl Size {
    fn add(&mut self, schema: &Schema, level: usize) -> Option<&'static str> {
        if level > MAX_LEVELS {
            return Some("too many levels");
        }
        match schema {
            Schema::Object(fields) => {
                let names: HashSet<_> = fields.iter().map(|(name, _)| name).collect();
                if names.len() < fields.len() {
                    return Some("a field twice");
                }
                self.fields += fields.len();
                self.chars += chars(fields.iter().map(|(name, _)| *name));
                fields.iter().find_map(|(_, of)| self.add(of, level + 1))
            }
            Schema::List { of, .. } => self.add(of, level + 1),
            Schema::OneOf(values) => {
                let different: HashSet<_> = values.iter().map(|v| v.to_lowercase()).collect();
                let length = chars(values.iter().copied());
                self.values += values.len();
                self.chars += length;
                if values.is_empty() {
                    Some("no values")
                } else if different.len() < values.len() {
                    Some("values that differ only in capitals")
                } else if values.len() > MANY_VALUES && length > MAX_CHARS_OF_MANY {
                    Some("too many characters for so many values")
                } else {
                    None
                }
            }
            Schema::Text { max_chars } => (*max_chars > MAX_TEXT).then_some("too long a text"),
        }
    }
}

fn chars<'a>(words: impl Iterator<Item = &'a str>) -> usize {
    words.map(|word| word.chars().count()).sum()
}

/// Reads JSON of a provider. `serde_json` stops at 128 levels and at numbers that are too large, but of a
/// field that comes twice it takes the last one. Here that is an error.
pub(super) fn strict(json: &[u8]) -> Option<Value> {
    serde_json::from_slice(json).ok().map(|Strict(value)| value)
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without a field twice")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, is_true: bool) -> Result<Value, E> {
        Ok(is_true.into())
    }

    fn visit_u64<E>(self, number: u64) -> Result<Value, E> {
        Ok(number.into())
    }

    fn visit_i64<E>(self, number: i64) -> Result<Value, E> {
        Ok(number.into())
    }

    fn visit_f64<E: Error>(self, number: f64) -> Result<Value, E> {
        let number = Number::from_f64(number).ok_or_else(|| E::custom("not a number"))?;
        Ok(number.into())
    }

    fn visit_str<E>(self, text: &str) -> Result<Value, E> {
        Ok(text.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut given: A) -> Result<Value, A::Error> {
        let mut list = vec![];
        while let Some(Strict(value)) = given.next_element()? {
            list.push(value);
        }
        Ok(list.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut given: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some((name, Strict(value))) = given.next_entry::<String, _>()? {
            if fields.insert(name, value).is_some() {
                return Err(A::Error::custom("a field twice"));
            }
        }
        Ok(fields.into())
    }
}
