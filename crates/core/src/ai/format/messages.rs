//! Anthropic: Messages.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Model, Thinking, checked, complete, has, listed, maybe_tokens, quoted,
    rules_of, text_at, tokens,
};
use crate::ai::Use;
use crate::ai::prices::{self, Prices};

pub(super) fn request(ask: &Ask) -> Value {
    let mut body = json!({
        "model": ask.model.id,
        "max_tokens": ask.max_answer,
        "system": [{
            "type": "text",
            "text": rules_of(ask),
            "cache_control": {"type": "ephemeral"},
        }],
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

pub(super) fn used(body: &Value, prices: Option<&Prices>) -> Option<Use> {
    let cached = maybe_tokens(body, "/usage/cache_read_input_tokens")?;
    let written = maybe_tokens(body, "/usage/cache_creation_input_tokens")?;
    let used = Use {
        // Here it is only what the cache has nothing to do with.
        input: tokens(body, "/usage/input_tokens")? + cached + written,
        cached,
        written,
        output: tokens(body, "/usage/output_tokens")?,
        cost: None,
    };
    checked(used, prices)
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
