mod answers;
mod requests;
mod schema;

use feedstone_core::ai::Rules;
use feedstone_core::ai::format::{Format, Model, Thinking};
use feedstone_core::ai::prices;
use feedstone_core::ai::schema::Schema;
use feedstone_core::catalogue;
use serde_json::Value;

const ALL: [Format; 4] = [
    Format::OpenAi,
    Format::Anthropic,
    Format::OpenRouter,
    Format::Own,
];

/// The answers of a provider, made from its documents. Each one names its page.
fn answers_of(format: Format) -> Value {
    let file = match format {
        Format::OpenAi => include_str!("openai.json"),
        Format::Anthropic => include_str!("anthropic.json"),
        Format::OpenRouter | Format::Own => include_str!("openrouter.json"),
    };
    serde_json::from_str(file).unwrap()
}

fn body_of(format: Format, name: &str) -> Value {
    let body = answers_of(format)[name]["body"].take();
    assert!(!body.is_null(), "{format:?} has no {name}");
    body
}

fn model(id: &str, thinking: Thinking) -> Model {
    Model {
        id: id.into(),
        name: id.into(),
        prices: prices::of(id),
        thinking,
        marks_cache: false,
        longest_input: None,
        longest_answer: None,
        answer_limit: "max_tokens",
    }
}

fn topics() -> Vec<&'static str> {
    catalogue::topics().iter().map(|t| t.id.as_str()).collect()
}

fn rules() -> Rules {
    Rules {
        version: 1,
        text: "Choose the topics.",
        topics: topics(),
    }
}

/// As the labels will ask.
fn labels() -> Schema {
    Schema::Object(vec![
        (
            "topics",
            Schema::List {
                of: Box::new(Schema::OneOf(topics())),
                max: 3,
            },
        ),
        ("words", Schema::Text { max_chars: 40 }),
    ])
}
