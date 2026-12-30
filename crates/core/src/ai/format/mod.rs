//! What is sent to a provider, and what is read of its answers. It touches no network.
//!
//! Every answer is outside content. Of an error only its meaning comes out of here, never its words,
//! because they can repeat what was sent.

mod chat;
mod messages;
mod responses;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::prices::Prices;
use super::schema::{Schema, strict};
use super::{Rules, Use};
use crate::extract::metadata::plain;
use crate::store::ai::Provider;

/// More tokens than any request can use, and few enough that sums and the database hold them.
const MOST_TOKENS: u64 = 1_000_000_000;
/// The most models of a list. The rest is cut.
pub(crate) const MAX_MODELS: usize = 1_000;
/// The longest name of a model, in characters.
const MAX_NAME: usize = 200;
/// What the schema is called where it needs a name.
const SCHEMA_NAME: &str = "answer";

/// How to speak with a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Responses.
    OpenAi,
    /// Messages.
    Anthropic,
    /// Chat Completions.
    OpenRouter,
    /// Chat Completions, at an address of the user.
    Own,
}

/// What a request is made of.
pub struct Ask<'a> {
    pub model: &'a Model,
    pub rules: &'a Rules,
    /// What the job is about, mostly the words of an article. The AI gets it apart from the rules.
    pub text: &'a str,
    pub schema: &'a Schema,
    /// In tokens, with the thinking.
    pub max_answer: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    /// For the user, as one line of plain text.
    pub name: String,
    /// As the provider names them. What a request can cost at most is [`Format::highest`].
    pub prices: Option<Prices>,
    pub thinking: Thinking,
    /// Whether we can mark what goes into the cache. Only OpenAI has models that refuse it.
    pub marks_cache: bool,
    /// In tokens, when the list says it. At OpenRouter the answer counts too.
    pub longest_input: Option<u64>,
    /// In tokens, with the thinking, when the list says it.
    pub longest_answer: Option<u64>,
    /// What Chat Completions calls the limit of an answer for this model.
    pub answer_limit: &'static str,
}

/// What a model takes about its thinking. With [`Thinking::Low`] and [`Thinking::Unknown`] an answer needs
/// room for it. The ledger stores these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Thinking {
    /// It never thinks, and nothing is said about it.
    Never,
    /// It can be turned off.
    Off,
    /// It cannot, so the model is asked for little.
    Low,
    /// Nothing is said about it, because the model could refuse that.
    Unknown,
}

impl Model {
    /// The same model without what it could refuse. It may think now, so an answer needs room for that.
    pub fn bare(&self) -> Self {
        Model {
            thinking: Thinking::Unknown,
            marks_cache: false,
            ..self.clone()
        }
    }
}

impl Thinking {
    fn effort(self) -> Option<&'static str> {
        match self {
            Thinking::Off => Some("none"),
            Thinking::Low => Some("low"),
            Thinking::Never | Thinking::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// `None` when the provider said nothing, or something that cannot be right. It is never nothing.
    pub used: Option<Use>,
    pub came: Came,
}

/// What an answer with the status of a success is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
    /// The provider says that it is whole. Whether it fits, [`Schema::read`] tells.
    Complete(String),
    DoesNotFit,
    /// It was longer than allowed.
    Cut,
    Refused,
    /// The same as [`Fault::RefusedByPolicy`].
    RefusedByPolicy,
    /// An error, or nothing that can be read. The work may have been done and paid.
    Unknown,
}

/// What an error means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The answer was longer than allowed.
    Cut,
    /// The AI, or a filter around it, refused this text.
    Refused,
    /// The provider refused this text by a rule of its own. Mostly the text is the reason, but the same code
    /// can mean that the account may no longer ask: then every text gets it.
    RefusedByPolicy,
    /// The work may have been done and paid.
    Unknown,
    KeyRefused,
    /// The money there, or a limit on it, is used up. `until` is what the provider says and can be wrong.
    NoMoney {
        until: Option<Timestamp>,
    },
    /// Too many requests at the moment.
    Busy,
    ModelGone,
    /// The account or the country may not do this.
    NotAllowed,
    /// The model does not know a field that it could do without, and did nothing. Once more with
    /// [`Model::bare`].
    FieldRefused,
    /// This one request is too long. Others are not.
    TooLarge,
    /// This request could cost more than the account may have open at once. A smaller one can pass, but with
    /// nearly no money left every one gets this, so it says nothing final about the text.
    TooDear,
    /// Something else about this one request.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a list of models that cannot be read")]
pub struct Unreadable;

impl From<Provider> for Format {
    fn from(provider: Provider) -> Format {
        match provider {
            Provider::OpenAi => Format::OpenAi,
            Provider::Anthropic => Format::Anthropic,
            Provider::OpenRouter => Format::OpenRouter,
            Provider::Own => Format::Own,
        }
    }
}

impl Format {
    /// Where requests go, below the address of the provider.
    pub fn path(self) -> &'static str {
        match self {
            Format::OpenAi => "/responses",
            Format::Anthropic => "/messages",
            Format::OpenRouter | Format::Own => "/chat/completions",
        }
    }

    /// Where the list of models is, with as few of them as the provider lets us ask for.
    pub fn models_path(self) -> &'static str {
        match self {
            Format::OpenAi | Format::Own => "/models",
            // Otherwise it gives 20.
            Format::Anthropic => "/models?limit=1000",
            Format::OpenRouter => "/models?supported_parameters=structured_outputs",
        }
    }

    /// What goes with every request, beside the key.
    pub fn headers(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Format::Anthropic => &[("anthropic-version", "2026-10-21")],
            _ => &[],
        }
    }

    /// The most that a request can cost, from the prices of the list. This is what is reserved.
    /// The answer costs as much, too, when the provider does not say what applied.
    pub fn highest(self, prices: &Prices) -> Prices {
        match self {
            Format::OpenAi | Format::Own => *prices,
            Format::Anthropic => messages::highest(prices),
            Format::OpenRouter => chat::highest(prices),
        }
    }

    /// Whether a request with this many tokens is too long for the model, when its list says how long one can be.
    pub fn is_too_long(self, model: &Model, input: u64, answer: u64) -> bool {
        let counted = match self {
            Format::OpenRouter => input.saturating_add(answer),
            Format::OpenAi | Format::Anthropic | Format::Own => input,
        };
        model.longest_input.is_some_and(|most| counted > most)
    }

    /// The body of a request, as JSON.
    pub fn request(self, ask: &Ask) -> String {
        let body = match self {
            Format::OpenAi => responses::request(ask),
            Format::Anthropic => messages::request(ask),
            Format::OpenRouter | Format::Own => chat::request(ask, self),
        };
        body.to_string()
    }

    /// Reads an answer that came with the status 200. The prices are those of the model that was asked.
    pub fn answer(self, body: &[u8], prices: Option<&Prices>) -> Answer {
        let Some(body) = strict(body) else {
            return Answer {
                used: None,
                came: Came::Unknown,
            };
        };
        let (used, came) = match self {
            Format::OpenAi => (responses::used(&body, prices), responses::came(&body)),
            Format::Anthropic => (messages::used(&body, prices), messages::came(&body)),
            Format::OpenRouter | Format::Own => {
                (chat::used(&body, prices, self), chat::came(&body))
            }
        };
        Answer { used, came }
    }

    pub fn models(self, body: &[u8]) -> Result<Vec<Model>, Unreadable> {
        let body = strict(body).ok_or(Unreadable)?;
        let list = match self {
            // The ChatGPT plan has a list of its own form.
            Format::OpenAi => body.get("data").or(body.get("models")),
            _ => body.get("data"),
        };
        let list = list.and_then(Value::as_array).ok_or(Unreadable)?;
        let read = match self {
            Format::OpenAi => responses::model,
            Format::Anthropic => messages::model,
            Format::OpenRouter => chat::model,
            Format::Own => chat::own_model,
        };
        let models: Vec<_> = list.iter().filter_map(read).take(MAX_MODELS).collect();
        // A list of which nothing can be read has another form now. It must not look as if all models were gone.
        match models.is_empty() && !list.is_empty() {
            true => Err(Unreadable),
            false => Ok(models),
        }
    }

    /// Reads an answer with any other status. What the provider names decides first, then the status.
    /// `should_retry` is its header `x-should-retry`.
    pub fn error(self, status: u16, body: &[u8], should_retry: Option<bool>) -> Fault {
        let body = strict(body).unwrap_or_default();
        let named = match self {
            Format::OpenAi => responses::fault(status, &body),
            Format::Anthropic => messages::fault(status, &body),
            Format::OpenRouter => chat::fault(status, &body),
            Format::Own => None,
        };
        named.unwrap_or(match status {
            // OpenRouter says so that the request alone is above a limit of tokens for each minute.
            429 if self == Format::OpenRouter && should_retry == Some(false) => Fault::TooLarge,
            401 => Fault::KeyRefused,
            402 => Fault::NoMoney { until: None },
            404 => Fault::ModelGone,
            408 => Fault::Unknown,
            413 => Fault::TooLarge,
            429 => Fault::Busy,
            400..=499 => Fault::Other,
            _ => Fault::Unknown,
        })
    }
}

/// The text of an article as one string of JSON, so that nothing in it can look like its end.
fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

fn rules_of(ask: &Ask) -> String {
    let mut rules = ask.rules.text.to_string();
    if !ask.rules.topics.is_empty() {
        rules += "\n\n";
        rules += &ask.rules.topics.join("\n");
    }
    rules
}

fn text_at<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
    value.pointer(path)?.as_str()
}

/// Whether something stands there. Providers write `null` for nothing.
fn has(value: &Value, field: &str) -> bool {
    value.get(field).is_some_and(|value| !value.is_null())
}

/// The texts of an answer as one, or that they are none.
fn complete<'a>(texts: impl Iterator<Item = Option<&'a str>>) -> Came {
    match texts.collect::<Option<String>>() {
        Some(text) => Came::Complete(text),
        None => Came::DoesNotFit,
    }
}

/// A number of tokens, which must be there.
fn tokens(value: &Value, path: &str) -> Option<u64> {
    let tokens = value.pointer(path)?.as_u64()?;
    (tokens <= MOST_TOKENS).then_some(tokens)
}

/// The same, but nothing there means none.
fn maybe_tokens(value: &Value, path: &str) -> Option<u64> {
    match value.pointer(path) {
        None | Some(Value::Null) => Some(0),
        Some(_) => tokens(value, path),
    }
}

/// What was written to the cache. Where that costs more than reading it plainly, an answer has to say it.
fn written(value: &Value, path: &str, prices: Option<&Prices>) -> Option<u64> {
    match prices {
        Some(prices) if prices.written > prices.input => tokens(value, path),
        _ => maybe_tokens(value, path),
    }
}

/// A length from a list, in tokens.
fn length(value: &Value, path: &str) -> Option<u64> {
    tokens(value, path).filter(|length| *length > 0)
}

/// Checks a use whose cost is not known yet, and adds it. `None` when the use cannot be right: no answer
/// comes from nothing, what the cache has is a part of the input, the thinking is one of the output, and
/// the `total` of the provider is not more than both.
fn checked(used: Use, thinking: u64, total: u64, prices: Option<&Prices>) -> Option<Use> {
    let is_right = used.input > 0
        && used.output > 0
        && used.cached + used.written <= used.input
        && thinking <= used.output
        && total <= used.input + used.output;
    let cost = match (used.cost, prices) {
        (None, Some(prices)) => Some(prices.cost(&used)?),
        (cost, _) => cost,
    };
    is_right.then_some(Use { cost, ..used })
}

/// A model of a list, or `None` when its ID is not one that can be shown and sent back.
fn listed(id: Option<&str>, name: Option<&str>) -> Option<Model> {
    let id = id.filter(|id| plain(id, MAX_NAME).as_deref() == Some(id))?;
    Some(Model {
        id: id.into(),
        name: name
            .and_then(|name| plain(name, MAX_NAME))
            .unwrap_or_else(|| id.into()),
        prices: None,
        thinking: Thinking::Unknown,
        marks_cache: false,
        longest_input: None,
        longest_answer: None,
        answer_limit: "max_tokens",
    })
}

/// The schema where OpenAI and those who copy it want it.
fn named_schema(schema: &Schema) -> Value {
    json!({"name": SCHEMA_NAME, "strict": true, "schema": schema.json()})
}
