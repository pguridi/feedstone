//! Chat Completions: OpenRouter, and the address of the user, such as Ollama or LM Studio.

use serde_json::{Value, json};

use super::{
    Ask, Came, Fault, Format, Model, Thinking, checked, complete, has, length, listed,
    maybe_tokens, named_schema, quoted, rules_of, text_at, tokens, written,
};
use crate::ai::Use;
use crate::ai::prices::{MOST_INPUT, Prices, billionths, dollars};

pub(super) fn request(ask: &Ask, format: Format) -> Value {
    let mut rules = rules_of(ask);
    if format == Format::Own {
        // Some take the schema only as a hint, or not at all.
        rules += "\n\nAnswer only with JSON that fits this schema:\n";
        rules += &ask.schema.json().to_string();
    }
    let mut body = json!({
        "model": ask.model.id,
        "messages": [
            {"role": "system", "content": rules},
            {"role": "user", "content": quoted(ask.text)},
        ],
        "response_format": {"type": "json_schema", "json_schema": named_schema(ask.schema)},
    });
    body[ask.model.answer_limit] = ask.max_answer.into();
    if format == Format::OpenRouter {
        let mut provider = json!({"data_collection": "deny", "require_parameters": true});
        if let Some(prices) = &ask.model.prices {
            let prices = highest(prices);
            // For a million tokens, as we count them too.
            provider["max_price"] = json!({
                "prompt": dollars(prices.input),
                "completion": dollars(prices.output),
                "request": dollars(prices.request),
            });
        }
        body["provider"] = provider;
        if let Some(effort) = ask.model.thinking.effort() {
            body["reasoning"] = json!({"effort": effort});
        }
    }
    body
}

pub(super) fn used(body: &Value, prices: Option<&Prices>, format: Format) -> Option<Use> {
    let cost = body.pointer("/usage/cost");
    // An own server cannot say what it costs.
    let cost = match cost.filter(|cost| format == Format::OpenRouter && !cost.is_null()) {
        Some(cost) => Some(billionths(&cost.as_number()?.to_string(), 0)?),
        None => None,
    };
    // With a key of the user at the provider behind it, this is only the fee of OpenRouter.
    let is_whole = body.pointer("/usage/is_byok") != Some(&Value::Bool(true));
    let cost = cost.filter(|cost| *cost > 0 && is_whole);
    // Our prices count only when it does not say what it cost.
    let prices = prices.filter(|_| cost.is_none());
    let prices = prices.map(|prices| format.highest(prices));
    let written_at = "/usage/prompt_tokens_details/cache_write_tokens";
    let used = Use {
        input: tokens(body, "/usage/prompt_tokens")?,
        cached: maybe_tokens(body, "/usage/prompt_tokens_details/cached_tokens")?,
        written: written(body, written_at, prices.as_ref())?,
        output: tokens(body, "/usage/completion_tokens")?,
        cost,
    };
    let thinking = maybe_tokens(body, "/usage/completion_tokens_details/reasoning_tokens")?;
    let total = maybe_tokens(body, "/usage/total_tokens")?;
    checked(used, thinking, total, prices.as_ref())
}

pub(super) fn came(body: &Value) -> Came {
    let choices = body["choices"].as_array().map_or(&[][..], Vec::as_slice);
    if let Some(failed) = [body]
        .into_iter()
        .chain(choices)
        .find(|part| has(part, "error"))
    {
        return match said(failed) {
            Some(Fault::Cut) => Came::Cut,
            Some(Fault::Refused) => Came::Refused,
            _ => Came::Unknown,
        };
    }
    let choice = match choices {
        [] => return Came::Unknown,
        [choice] => choice,
        _ => return Came::DoesNotFit,
    };
    match text_at(choice, "/finish_reason") {
        Some("stop") if has(&choice["message"], "refusal") => Came::Refused,
        Some("stop") => complete([text_at(choice, "/message/content")].into_iter()),
        Some("length") => Came::Cut,
        Some("content_filter") => Came::Refused,
        _ => Came::Unknown,
    }
}

/// What the AI itself did, by the typed code of an error.
fn said(body: &Value) -> Option<Fault> {
    match text_at(body, "/error/metadata/error_type")? {
        "max_tokens_exceeded" => Some(Fault::Cut),
        "context_length_exceeded" => Some(Fault::TooLarge),
        "refusal" | "content_policy_violation" => Some(Fault::Refused),
        _ => None,
    }
}

/// A model of an own server. What it says about prices and thinking is not asked.
pub(super) fn own_model(entry: &Value) -> Option<Model> {
    listed(text_at(entry, "/id"), text_at(entry, "/name"))
}

pub(super) fn model(entry: &Value) -> Option<Model> {
    let prices = highest_prices(&entry["pricing"]);
    let parameters = entry["supported_parameters"].as_array()?;
    let takes = |name: &&str| parameters.iter().any(|one| one == name);
    // Some take only batches. A list that does not say it is no reason.
    let ways = entry["endpoints"].as_array();
    let can_chat = ways.is_none_or(|ways| ways.iter().any(|way| way == "/api/v1/chat/completions"));
    if !can_chat || !takes(&"structured_outputs") {
        return None;
    }
    // More providers know the older name. With neither, an answer would have no limit.
    let answer_limit = ["max_tokens", "max_completion_tokens"]
        .into_iter()
        .find(takes)?;
    let takes_reasoning = takes(&"reasoning");
    let is_mandatory = entry.pointer("/reasoning/mandatory") == Some(&Value::Bool(true));
    let efforts = entry.pointer("/reasoning/supported_efforts");
    let takes_low = match efforts.and_then(Value::as_array) {
        Some(efforts) => efforts.iter().any(|effort| effort == "low"),
        None => true,
    };
    let thinking = match (takes_reasoning, is_mandatory) {
        (true, false) => Thinking::Off,
        (true, true) if takes_low => Thinking::Low,
        // A router has no price of its own, and may choose a model that thinks.
        (false, _) if !has(entry, "reasoning") && prices.is_some() => Thinking::Never,
        _ => Thinking::Unknown,
    };
    Some(Model {
        prices,
        thinking,
        longest_input: ["/context_length", "/top_provider/context_length"]
            .iter()
            .filter_map(|path| length(entry, path))
            .min(),
        longest_answer: length(entry, "/top_provider/max_completion_tokens"),
        answer_limit,
        ..own_model(entry)?
    })
}

/// The list has the price of one provider, sometimes of a slow one for half. The usual ones for the same
/// model must fit too.
pub(super) fn highest(prices: &Prices) -> Prices {
    prices.map(|price| price.saturating_mul(2))
}

/// The highest of all prices that can apply to a request of ours, by hour, day and length. `None` when one
/// is missing or cannot be read, also for a router, which has -1.
fn highest_prices(pricing: &Value) -> Option<Prices> {
    let read = |entry: &Value, name: &str, times_ten_to: i32| match entry.get(name) {
        None | Some(Value::Null) => Some(None),
        Some(price) => billionths(price.as_str()?, times_ten_to).map(Some),
    };
    let is_far = |entry: &&Value| {
        ["min_prompt_tokens", "min_unit_index"]
            .iter()
            .any(|name| entry[name].as_u64() >= Some(MOST_INPUT))
    };
    let changes = match pricing.get("overrides") {
        None | Some(Value::Null) => &[][..],
        Some(changes) => changes.as_array()?,
    };
    let highest = |name, times_ten_to| {
        let changes = changes.iter().filter(|entry| !is_far(entry));
        let prices = [pricing].into_iter().chain(changes);
        prices
            .map(|entry| read(entry, name, times_ten_to))
            .try_fold(None, |most, price| Some(most.max(price?)))
    };
    // From dollars for one token to a million. What the list leaves out has no price of its own, whatever
    // a change says about it.
    let of_tokens = |name| match has(pricing, name) {
        true => highest(name, 6),
        false => Some(None),
    };
    let input = of_tokens("prompt")??;
    let output = of_tokens("completion")??;
    Some(Prices {
        input,
        cached: of_tokens("input_cache_read")?.unwrap_or(input),
        written: of_tokens("input_cache_write")?.unwrap_or(input),
        output: output.max(highest("internal_reasoning", 6)?.unwrap_or(0)),
        request: highest("request", 0)?.unwrap_or(0),
    })
}

/// Only for OpenRouter: an own server has no codes that we know.
pub(super) fn fault(status: u16, body: &Value) -> Option<Fault> {
    let until = text_at(body, "/error/metadata/resets_at").and_then(|time| time.parse().ok());
    if text_at(body, "/error/metadata/reason") == Some("weight_exceeds_budget") {
        return Some(Fault::TooDear);
    }
    match text_at(body, "/error/metadata/limit_source") {
        Some("openrouter_in_flight_budget") => Some(Fault::Busy),
        Some(
            "openrouter_credits"
            | "openrouter_key_limit"
            | "openrouter_guardrail_budget"
            | "openrouter_workspace_budget",
        ) => Some(Fault::NoMoney { until }),
        _ if (400..500).contains(&status) => said(body),
        _ => None,
    }
}
