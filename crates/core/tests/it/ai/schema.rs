//! The schema that is sent, and the check of what comes back.

use feedstone_core::ai::schema::{DoesNotFit, Schema};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{labels, topics};

#[derive(Debug, Deserialize, PartialEq)]
struct Labels {
    topics: Vec<String>,
    words: String,
}

fn read(answer: &str) -> Result<Labels, DoesNotFit> {
    labels().read(answer)
}

#[test]
fn the_schema_has_only_what_every_provider_takes() {
    let schema = Schema::Object(vec![
        (
            "list",
            Schema::List {
                of: Box::new(Schema::OneOf(vec!["a", "b"])),
                max: 3,
            },
        ),
        ("text", Schema::Text { max_chars: 40 }),
    ]);
    let expected = json!({
        "type": "object",
        "properties": {
            "list": {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}},
            "text": {"type": "string"},
        },
        "required": ["list", "text"],
        "additionalProperties": false,
    });
    assert_eq!(schema.json(), expected);
}

#[test]
fn the_topics_keep_every_written_limit() {
    assert_eq!(topics().len(), 129);
    assert_eq!(labels().broken_limit(), None);
}

#[test]
fn a_schema_above_a_limit_is_found() {
    fn many(count: usize, length: usize) -> Vec<&'static str> {
        let word = |n| &*format!("{n:0length$}").leak();
        (0..count).map(word).collect()
    }
    let object = |schema| Schema::Object(vec![("a", schema)]);
    let deep = |levels: usize| {
        let text = Schema::Text { max_chars: 1 };
        (1..levels).fold(text, |schema, _| object(schema))
    };
    let one_of = |values| object(Schema::OneOf(values));
    for good in [deep(10), one_of(many(1_000, 15)), one_of(many(250, 400))] {
        assert_eq!(good.broken_limit(), None);
    }
    let twice = vec![("a", deep(1)), ("a", deep(1))];
    let halves = ["a", "b"].map(|name| (name, Schema::OneOf(many(501, 4))));
    for bad in [
        deep(1),
        deep(11),
        one_of(many(1_001, 4)),
        one_of(many(251, 60)),
        one_of(many(250, 500)),
        one_of(vec!["Law", "law"]),
        one_of(vec!["Época", "época"]),
        one_of(vec![]),
        Schema::Object(twice),
        Schema::Object(halves.into()),
        object(Schema::Text { max_chars: 100_000 }),
    ] {
        assert!(bad.broken_limit().is_some(), "{bad:?}");
    }
}

#[test]
fn a_topic_with_other_capitals_is_ours() {
    let labels = read(r#" {"words": "a", "topics": ["Economy", "WORLD_news"]} "#).unwrap();
    assert_eq!(labels.topics, ["economy", "world_news"]);

    let brands = Schema::Object(vec![("brand", Schema::OneOf(vec!["GitHub", "LaTeX"]))]);
    let answer: Value = brands.read(r#"{"brand":"github"}"#).unwrap();
    assert_eq!(answer, json!({"brand": "GitHub"}));
}

#[test]
fn a_field_twice() {
    for answer in [
        r#"{"topics":["law"],"topics":["economy"],"words":"a"}"#,
        r#"{"topics":["law"],"words":"a","words":"a"}"#,
        r#"{"topics":["law"],"words":"a","\u0077ords":"b"}"#,
    ] {
        assert_eq!(read(answer), Err(DoesNotFit), "{answer}");
    }
}

#[test]
fn the_same_topic_twice_counts_once() {
    let labels = read(r#"{"topics":["law","economy","LAW"],"words":"a"}"#).unwrap();
    assert_eq!(labels.topics, ["law", "economy"]);
}

#[test]
fn what_does_not_fit_is_refused() {
    let long = json!({"topics": [], "words": "a".repeat(41)}).to_string();
    let deep = format!(
        r#"{{"topics":{}{},"words":"a"}}"#,
        "[".repeat(400_000),
        "]".repeat(400_000)
    );
    for answer in [
        "",
        "null",
        "[]",
        "{}",
        r#""text""#,
        r#"{"topics":[]}"#,
        r#"{"topics":[],"words":null}"#,
        r#"{"topics":[],"words":5}"#,
        r#"{"topics":[],"words":["a"]}"#,
        r#"{"topics":"law","words":"a"}"#,
        r#"{"topics":[1e999],"words":"a"}"#,
        r#"{"topics":[99999999999999999999999999],"words":"a"}"#,
        r#"{"topics":["law","law","law","law"],"words":"a"}"#,
        r#"{"topics":["none of ours"],"words":"a"}"#,
        "{\"topics\":[\"law\u{200b}\"],\"words\":\"a\"}",
        r#"{"topics":[],"words":"a","more":1}"#,
        r#"{"topics":[],"words":"a"} {"topics":[],"words":"a"}"#,
        r#"{"topics":[],"words":"\ud800"}"#,
        r#"{"topics":[],"words":"a""#,
        &long,
        &deep,
    ] {
        assert_eq!(read(answer), Err(DoesNotFit), "{:.80}", answer);
    }
}

#[test]
fn invisible_signs_are_taken_out_of_a_text() {
    let answer = json!({"topics": [], "words": "ba\u{202e}nk\u{0}\n \u{200b}court\u{e0041}"});
    assert_eq!(read(&answer.to_string()).unwrap().words, "bank court");
    let answer = json!({"topics": [], "words": "\u{200b}\u{2066}"}).to_string();
    assert_eq!(read(&answer).unwrap().words, "");
}

#[test]
fn a_type_that_is_not_that_of_the_schema_is_no_panic() {
    let answer = r#"{"topics":[],"words":"a"}"#;
    assert_eq!(labels().read::<u8>(answer), Err(DoesNotFit));
    assert!(labels().read::<Value>(answer).is_ok());
}
