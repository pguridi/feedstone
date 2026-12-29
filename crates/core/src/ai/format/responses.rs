//! OpenAI: Responses. The stream of the ChatGPT plan is not here.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Model, Thinking, checked, complete, has, listed, maybe_tokens, named_schema,
    quoted, rules_of, text_at, tokens,
};
use crate::ai::Use;
use crate::ai::prices::{self, Prices};

/// What the documents say about the thinking of a model, because the list does not. For any other nothing
/// is said, and it works too.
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

/// Whether a model lets us mark what goes into the cache: GPT-5.6 and later, also those that came after
/// this app. https://developers.openai.com/api/docs/guides/prompt-caching
fn marks_cache(model: &str) -> bool {
    let version = model.strip_prefix("gpt-").unwrap_or_default();
    let version = version.split('-').next().unwrap_or_default();
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    let number = |digits: &str| {
        let is_number = digits.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| digits.parse::<u32>().ok()).flatten()
    };
    number(major).zip(number(minor)) >= Some((5, 6))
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
    // Otherwise the tier of the project counts, and a fast one costs twice as much. A second try leaves it
    // out only where no price depends on it.
    if !ask.is_bare || ask.model.prices.is_some() {
        body["service_tier"] = "default".into();
    }
    if !ask.is_bare && marks_cache(&ask.model.id) {
        // By itself OpenAI would also write each article to the cache, which costs more than reading it.
        rules["prompt_cache_breakpoint"] = json!({"mode": "explicit"});
        body["prompt_cache_options"] = json!({"mode": "explicit"});
    }
    if let Some(effort) = ask.effort() {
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
    // Any other tier has other prices.
    if prices.is_some() && text_at(body, "/service_tier") != Some("default") {
        return None;
    }
    let used = Use {
        input: tokens(body, "/usage/input_tokens")?,
        cached: maybe_tokens(body, "/usage/input_tokens_details/cached_tokens")?,
        written: maybe_tokens(body, "/usage/input_tokens_details/cache_write_tokens")?,
        output: tokens(body, "/usage/output_tokens")?,
        cost: None,
    };
    let thinking = maybe_tokens(body, "/usage/output_tokens_details/reasoning_tokens")?;
    let total = maybe_tokens(body, "/usage/total_tokens")?;
    checked(used, thinking, total, prices)
}

/// Whether OpenAI refused the text itself, by one of its rules. The connection has nothing to do with it.
fn is_policy(code: &str) -> bool {
    code.ends_with("_policy") || code.ends_with("_policy_violation")
}

pub(super) fn came(body: &Value) -> Came {
    if text_at(body, "/error/code").is_some_and(|code| is_policy(code) || code == "invalid_prompt")
    {
        return Came::Refused;
    }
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
    let field = text_at(body, "/error/param");
    // Without a field that every request needs, there is no second try.
    let is_extra = field.is_none_or(|field| {
        let extras = ["reasoning", "prompt_cache", "service_tier"];
        extras.iter().any(|extra| field.contains(extra))
    });
    match (status, text_at(body, "/error/code").unwrap_or_default()) {
        (400..=499, code) if is_policy(code) => Some(Fault::Refused),
        (400, "unsupported_parameter" | "unsupported_value") if is_extra => {
            Some(Fault::FieldRefused)
        }
        (400, "context_length_exceeded") => Some(Fault::TooLarge),
        // The project forbids the usual tier, so every request would end like this.
        (400, _) if field == Some("service_tier") => Some(Fault::NotAllowed),
        (
            429,
            "credit_balance_exhausted"
            | "organization_spend_limit_exceeded"
            | "project_spend_limit_exceeded"
            | "api_key_spend_limit_exceeded"
            | "organization_usage_limit_exceeded"
            | "billing_not_active",
        ) => Some(no_money),
        (429, _) if text_at(body, "/error/type") == Some("insufficient_quota") => Some(no_money),
        // Any other 403 of the documents is about the country, or what the account may do.
        (403, _) | (401, "subscription_sharing_invalid_user") => Some(Fault::NotAllowed),
        _ => None,
    }
}
