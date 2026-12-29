//! Anthropic: Messages.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Model, Thinking, checked, complete, has, length, listed, maybe_tokens,
    quoted, rules_of, text_at, tokens, written,
};
use crate::ai::Use;
use crate::ai::prices::{self, Prices};

pub(super) fn request(ask: &Ask) -> Value {
    let mut body = json!({
        "model": ask.model.id,
        "max_tokens": ask.max_answer,
        "system": [{"type": "text", "text": rules_of(ask), "cache_control": {"type": "ephemeral"}}],
        "messages": [{"role": "user", "content": quoted(ask.text)}],
        "output_config": {"format": {"type": "json_schema", "schema": ask.schema.json()}},
    });
    match ask.model.thinking {
        Thinking::Off => body["thinking"] = json!({"type": "disabled"}),
        Thinking::Low => body["output_config"]["effort"] = "low".into(),
        Thinking::Never | Thinking::Unknown => {}
    }
    body
}

/// A workspace can keep its requests in one country, which costs a tenth more.
/// https://platform.claude.com/docs/en/manage-claude/data-residency
pub(super) fn highest(prices: &Prices) -> Prices {
    prices.map(|price| price.saturating_add(price.div_ceil(10)))
}

pub(super) fn used(body: &Value, prices: Option<&Prices>) -> Option<Use> {
    // We ask for none of this, and each has other prices.
    let is_usual = ["service_tier", "speed"]
        .iter()
        .all(|field| !has(&body["usage"], field) || body["usage"][field] == "standard");
    let for_an_hour = maybe_tokens(body, "/usage/cache_creation/ephemeral_1h_input_tokens")?;
    if prices.is_some() && !(is_usual && for_an_hour == 0) {
        return None;
    }
    let is_global = text_at(body, "/usage/inference_geo") == Some("global");
    let prices = prices.map(|prices| match is_global {
        true => *prices,
        false => highest(prices),
    });
    let cached = maybe_tokens(body, "/usage/cache_read_input_tokens")?;
    let written = written(body, "/usage/cache_creation_input_tokens", prices.as_ref())?;
    let for_minutes = maybe_tokens(body, "/usage/cache_creation/ephemeral_5m_input_tokens")?;
    if has(&body["usage"], "cache_creation") && for_minutes + for_an_hour != written {
        return None;
    }
    let used = Use {
        // Here it is only what the cache has nothing to do with.
        input: tokens(body, "/usage/input_tokens")? + cached + written,
        cached,
        written,
        output: tokens(body, "/usage/output_tokens")?,
        cost: None,
    };
    let thinking = maybe_tokens(body, "/usage/output_tokens_details/thinking_tokens")?;
    checked(used, thinking, 0, prices.as_ref())
}

pub(super) fn came(body: &Value) -> Came {
    if has(body, "error") {
        return Came::Unknown;
    }
    match text_at(body, "/stop_reason") {
        Some("end_turn") => {
            let parts = body["content"].as_array().into_iter().flatten();
            let texts = parts.filter(|part| part["type"] == "text");
            complete(texts.map(|part| part["text"].as_str()))
        }
        Some("max_tokens" | "model_context_window_exceeded") => Came::Cut,
        Some("refusal") => Came::Refused,
        Some("schema_enforcement_failed") => Came::DoesNotFit,
        _ => Came::Unknown,
    }
}

pub(super) fn model(entry: &Value) -> Option<Model> {
    // A retired one refuses every request. What the list does not say is no reason.
    let schema = entry.pointer("/capabilities/structured_outputs/supported");
    if text_at(entry, "/lifecycle") == Some("retired") || schema == Some(&Value::Bool(false)) {
        return None;
    }
    let model = listed(text_at(entry, "/id"), text_at(entry, "/display_name"))?;
    let can = |path: &str| entry.pointer(path) == Some(&Value::Bool(true));
    let thinking = if can("/capabilities/thinking/types/disabled/supported") {
        Thinking::Off
    } else if can("/capabilities/effort/low/supported") {
        Thinking::Low
    } else {
        Thinking::Unknown
    };
    Some(Model {
        prices: prices::of(&model.id),
        thinking,
        longest_input: length(entry, "/max_input_tokens"),
        longest_answer: length(entry, "/max_tokens"),
        ..model
    })
}

pub(super) fn fault(status: u16, body: &Value) -> Option<Fault> {
    let code = text_at(body, "/error/details/error_code").unwrap_or_default();
    let message = text_at(body, "/error/message").unwrap_or_default();
    match (status, code) {
        (429, "enforced_spend_limit_reached" | "contract_spend_limit_reached") => {
            Some(Fault::NoMoney { until: None })
        }
        // A limit that the user set there has no code.
        (400, _) if message.starts_with("You have reached your specified") => {
            Some(Fault::NoMoney { until: None })
        }
        (400, "organization_on_hold") => Some(Fault::NotAllowed),
        (403, _) if text_at(body, "/error/type") == Some("permission_error") => {
            Some(Fault::NotAllowed)
        }
        _ => None,
    }
}
