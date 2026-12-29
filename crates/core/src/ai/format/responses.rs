//! OpenAI: Responses. The stream of the ChatGPT plan is not here.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Model, Thinking, checked, complete, has, listed, maybe_tokens, named_schema,
    quoted, rules_of, text_at, tokens, written,
};
use crate::ai::Use;
use crate::ai::prices::{self, Prices};

/// What the documents say about the thinking of a model, because the list does not. For any other nothing
/// is said, and it works too.
/// https://developers.openai.com/api/docs/guides/reasoning
fn known(model: &str) -> Thinking {
    match model {
        "gpt-6-luna" => Thinking::Off,
        "gpt-6-astra" | "gpt-6.1-sol" | "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.3-astra" => {
            Thinking::Low
        }
        _ => Thinking::Unknown,
    }
}

/// Whether a model lets us mark what goes into the cache: GPT-5.6 and later, also those that came after
/// this app. https://developers.openai.com/api/docs/guides/prompt-caching
fn marks_cache(model: &str) -> bool {
    let Some(version) = model.strip_prefix("gpt-") else {
        return false;
    };
    let version = version
        .split_once('-')
        .map_or(version, |(version, _)| version);
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    // `parse` alone would take "+6".
    let number = |digits: &str| {
        digits
            .parse::<u32>()
            .ok()
            .filter(|_| !digits.starts_with('+'))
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
        // Otherwise the tier of the project counts, and a fast one costs twice as much.
        "service_tier": "default",
        "max_output_tokens": ask.max_answer,
        "text": {"format": format},
    });
    if ask.model.marks_cache {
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
    // Any other tier has other prices.
    if prices.is_some() && text_at(body, "/service_tier") != Some("default") {
        return None;
    }
    let used = Use {
        input: tokens(body, "/usage/input_tokens")?,
        cached: maybe_tokens(body, "/usage/input_tokens_details/cached_tokens")?,
        written: written(
            body,
            "/usage/input_tokens_details/cache_write_tokens",
            prices,
        )?,
        output: tokens(body, "/usage/output_tokens")?,
        cost: None,
    };
    let thinking = maybe_tokens(body, "/usage/output_tokens_details/reasoning_tokens")?;
    let total = maybe_tokens(body, "/usage/total_tokens")?;
    checked(used, thinking, total, prices)
}

/// Whether OpenAI refused by one of its rules.
fn is_policy(code: &str) -> bool {
    code.ends_with("_policy") || code.ends_with("_policy_violation")
}

pub(super) fn came(body: &Value) -> Came {
    match text_at(body, "/error/code") {
        Some("invalid_prompt") => return Came::Refused,
        Some(code) if is_policy(code) => return Came::RefusedByPolicy,
        _ => {}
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
        thinking: known(&model.id),
        marks_cache: marks_cache(&model.id),
        ..model
    })
}

pub(super) fn fault(status: u16, body: &Value) -> Option<Fault> {
    let no_money = Fault::NoMoney { until: None };
    let field = text_at(body, "/error/param");
    // What `Model::bare` leaves out. Without any other field there is no request.
    let is_extra =
        field.is_none_or(|field| field.contains("reasoning") || field.contains("prompt_cache"));
    match (status, text_at(body, "/error/code").unwrap_or_default()) {
        // The project forbids the usual tier, so every request would end like this.
        (400, _) if field == Some("service_tier") => Some(Fault::NotAllowed),
        (400 | 402..=499, code) if is_policy(code) => Some(Fault::RefusedByPolicy),
        (400, "unsupported_parameter" | "unsupported_value") => Some(match is_extra {
            true => Fault::FieldRefused,
            false => Fault::Other,
        }),
        (400, "context_length_exceeded") => Some(Fault::TooLarge),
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
