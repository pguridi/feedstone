//! OpenAI: Responses. The stream of the ChatGPT plan is not here.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Model, Thinking, checked, complete, has, listed, maybe_tokens, named_schema,
    quoted, rules_of, text_at, tokens,
};
use crate::ai::Use;
use crate::ai::prices::{self, Prices};

/// What a model takes, where the documents say it. All of these let us mark what goes into the cache.
/// https://developers.openai.com/api/docs/guides/reasoning
fn known(model: &str) -> Option<Thinking> {
    match model {
        "gpt-6-luna" => Some(Thinking::Off),
        "gpt-6-astra" | "gpt-6.1-sol" | "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.3-astra" => {
            Some(Thinking::Low)
        }
        _ => None,
    }
}

pub(super) fn request(ask: &Ask) -> Value {
    let mut format = named_schema(ask.schema);
    format["type"] = "json_schema".into();
    let mut rules = json!({"type": "input_text", "text": rules_of(ask)});
    let mut body = json!({
        "model": ask.model.id,
        "store": false,
        "max_output_tokens": ask.max_answer,
        "text": {"format": format},
    });
    if known(&ask.model.id).is_some() {
        // By itself OpenAI would also write each article to the cache, which costs more than reading it.
        rules["prompt_cache_breakpoint"] = json!({"mode": "explicit"});
        body["prompt_cache_options"] = json!({"mode": "explicit"});
    }
    if let Some(effort) = ask.model.thinking.effort() {
        body["reasoning"] = json!({"effort": effort});
    }
    // Not in `instructions`: newer models put those behind the text, where they are never cached.
    body["input"] = json!([
        {"role": "developer", "content": [rules]},
        {"role": "user", "content": [{"type": "input_text", "text": quoted(ask.text)}]},
    ]);
    body
}

pub(super) fn used(body: &Value, prices: Option<&Prices>) -> Option<Use> {
    let used = Use {
        input: tokens(body, "/usage/input_tokens")?,
        cached: maybe_tokens(body, "/usage/input_tokens_details/cached_tokens")?,
        written: maybe_tokens(body, "/usage/input_tokens_details/cache_write_tokens")?,
        output: tokens(body, "/usage/output_tokens")?,
        cost: None,
    };
    checked(used, prices)
}

pub(super) fn came(body: &Value) -> Came {
    let status = text_at(body, "/status");
    if has(body, "error") || !matches!(status, Some("completed" | "incomplete")) {
        return Came::Unknown;
    }
    let output = body["output"].as_array().into_iter().flatten();
    let is_answer = |item: &&Value| item["type"] == "message" && item["phase"] != "commentary";
    let parts = output.filter(is_answer);
    let parts = parts.flat_map(|item| item["content"].as_array().into_iter().flatten());
    if parts.clone().any(|part| part["type"] == "refusal")
        || text_at(body, "/incomplete_details/reason") == Some("content_filter")
    {
        Came::Refused
    } else if status == Some("incomplete") {
        Came::Cut
    } else {
        let texts = parts.filter(|part| part["type"] == "output_text");
        complete(texts.map(|part| part["text"].as_str()))
    }
}

pub(super) fn model(entry: &Value) -> Option<Model> {
    // The ChatGPT plan has other names for the fields, and models that are not for a list.
    if entry.get("visibility").is_some_and(|shown| shown != "list") {
        return None;
    }
    let id = text_at(entry, "/id").or(text_at(entry, "/slug"));
    let model = listed(id, text_at(entry, "/display_name"))?;
    Some(Model {
        prices: prices::of(&model.id),
        thinking: known(&model.id).unwrap_or(Thinking::Unknown),
        ..model
    })
}

pub(super) fn fault(status: u16, body: &Value) -> Option<Fault> {
    let no_money = Fault::NoMoney { until: None };
    match (status, text_at(body, "/error/code").unwrap_or_default()) {
        (
            429,
            "credit_balance_exhausted"
            | "organization_spend_limit_exceeded"
            | "project_spend_limit_exceeded"
            | "api_key_spend_limit_exceeded"
            | "organization_usage_limit_exceeded",
        ) => Some(no_money),
        (429, _) if text_at(body, "/error/type") == Some("insufficient_quota") => Some(no_money),
        // The documents know a 403 only for the country and for what the account may do.
        (403, _) | (401, "subscription_sharing_invalid_user") => Some(Fault::NotAllowed),
        _ => None,
    }
}
