//! What comes back: answers, errors and lists of models.

use feedstone_core::ai::Use;
use feedstone_core::ai::format::{Answer, Came, Fault, Format, Model, Thinking};
use feedstone_core::ai::prices::{self, Prices, billionths};
use serde_json::{Value, json};

use super::{ALL, answers_of, body_of};

const KNOWN: [Format; 3] = [Format::OpenAi, Format::Anthropic, Format::OpenRouter];
const TEXT: &str = r#"{"topics":["economy","law"],"words":"bank, court"}"#;
/// 500 plain, 3,000 from the cache, 500 written to it and 60 as the answer.
const COST: u64 = 500 * 100 + 3_000 * 10 + 500 * 125 + 60 * 500;
const USE: Use = Use {
    input: 4_000,
    cached: 3_000,
    written: 500,
    output: 60,
    cost: Some(COST),
};

fn read(format: Format, body: &Value) -> Answer {
    let luna = prices::of("gpt-6-luna");
    let prices = luna.as_ref().filter(|_| format != Format::Own);
    format.answer(body.to_string().as_bytes(), prices)
}

fn came(format: Format, name: &str) -> Came {
    read(format, &body_of(format, name)).came
}

/// Where the use stands, and in it the tokens of the input and of the answer.
fn use_fields(format: Format) -> (&'static str, &'static str) {
    match format {
        Format::OpenAi | Format::Anthropic => ("input_tokens", "output_tokens"),
        Format::OpenRouter | Format::Own => ("prompt_tokens", "completion_tokens"),
    }
}

#[test]
fn reads_the_answers_of_all_three() {
    for format in KNOWN {
        let answer = read(format, &body_of(format, "complete"));
        assert_eq!(answer.came, Came::Complete(TEXT.into()), "{format:?}");
        assert!(answer.used.is_some());
    }
    assert_eq!(came(Format::Own, "complete"), Came::Complete(TEXT.into()));
}

#[test]
fn the_cache_is_counted_once() {
    for format in KNOWN {
        let mut body = body_of(format, "complete");
        let mut expected = USE;
        if format == Format::OpenRouter {
            assert_eq!(read(format, &body).used.unwrap().cost, Some(172_500));
            // Nobody says which provider it was, so it costs as much as was allowed.
            body["usage"]["cost"] = Value::Null;
            expected.cost = Some(2 * COST);
        }
        assert_eq!(read(format, &body).used, Some(expected), "{format:?}");
    }
    let own = read(Format::Own, &body_of(Format::Own, "complete")).used;
    assert_eq!(own, Some(Use { cost: None, ..USE }));
}

/// https://developers.openai.com/api/docs/guides/fast-mode: twice the price, as a project can set it.
#[test]
fn another_tier_has_no_cost_of_ours() {
    let mut body = body_of(Format::OpenAi, "complete");
    for tier in [
        json!("priority"),
        json!("flex"),
        json!("new"),
        json!(1),
        Value::Null,
    ] {
        body["service_tier"] = tier.clone();
        assert_eq!(read(Format::OpenAi, &body).used, None, "{tier}");
        // The tokens are right, and without a price they are all that counts.
        let used = Format::OpenAi
            .answer(body.to_string().as_bytes(), None)
            .used;
        assert_eq!(used, Some(Use { cost: None, ..USE }));
    }
    for (field, value) in [
        ("service_tier", json!("priority")),
        ("service_tier", json!("new")),
        ("speed", json!("fast")),
        ("speed", json!(2)),
        (
            "cache_creation",
            json!({"ephemeral_1h_input_tokens": 500, "ephemeral_5m_input_tokens": 0}),
        ),
        ("cache_creation", json!({"ephemeral_1h_input_tokens": "a"})),
    ] {
        let mut body = body_of(Format::Anthropic, "complete");
        body["usage"][field] = value.clone();
        assert_eq!(read(Format::Anthropic, &body).used, None, "{field} {value}");
    }
}

/// https://platform.claude.com/docs/en/manage-claude/data-residency
#[test]
fn a_place_that_is_not_global_costs_a_tenth_more() {
    let cost = |place: Value| {
        let mut body = body_of(Format::Anthropic, "complete");
        body["usage"]["inference_geo"] = place;
        read(Format::Anthropic, &body).used.unwrap().cost.unwrap()
    };
    assert_eq!(cost(json!("global")), COST);
    for place in [json!("us"), json!("new"), json!(5), Value::Null] {
        assert_eq!(cost(place), COST / 10 * 11);
    }
    let odd = Prices {
        input: 1,
        cached: 10,
        written: 11,
        output: u64::MAX,
        request: 0,
    };
    let highest = Prices {
        input: 2,
        cached: 11,
        written: 13,
        output: u64::MAX,
        request: 0,
    };
    assert_eq!(Format::Anthropic.highest(&odd), highest);
    assert_eq!(Format::OpenAi.highest(&odd), odd);
}

#[test]
fn numbers_that_contradict_each_other_are_unknown() {
    for (format, field) in [
        (
            Format::OpenAi,
            "/usage/output_tokens_details/reasoning_tokens",
        ),
        (Format::OpenAi, "/usage/total_tokens"),
        (
            Format::Anthropic,
            "/usage/output_tokens_details/thinking_tokens",
        ),
        (
            Format::OpenRouter,
            "/usage/completion_tokens_details/reasoning_tokens",
        ),
        (Format::OpenRouter, "/usage/total_tokens"),
        (Format::Own, "/usage/total_tokens"),
    ] {
        for value in [json!(5_000), json!(-1), json!("a")] {
            let mut body = body_of(format, "complete");
            *body.pointer_mut(field).unwrap() = value.clone();
            assert_eq!(read(format, &body).used, None, "{format:?} {field} {value}");
        }
    }
}

/// The text was the reason, so a day later it would happen again.
#[test]
fn a_refusal_by_a_rule_of_openai_inside_a_success() {
    for code in [
        "misalignment_policy_violation",
        "bio_policy",
        "cyber_policy",
        "invalid_prompt",
    ] {
        let mut body = body_of(Format::OpenAi, "failed");
        body["error"]["code"] = json!(code);
        assert_eq!(read(Format::OpenAi, &body).came, Came::Refused, "{code}");
    }
}

#[test]
fn a_cut_or_refused_answer_counts() {
    for (format, name, expected) in [
        (Format::OpenAi, "cut", Came::Cut),
        (Format::OpenAi, "filtered", Came::Refused),
        (Format::OpenAi, "refused", Came::Refused),
        (Format::Anthropic, "cut", Came::Cut),
        (Format::Anthropic, "window", Came::Cut),
        (Format::Anthropic, "refused", Came::Refused),
        (Format::Anthropic, "schema_failed", Came::DoesNotFit),
        (Format::OpenRouter, "cut", Came::Cut),
        (Format::OpenRouter, "refused", Came::Refused),
    ] {
        let answer = read(format, &body_of(format, name));
        assert_eq!(answer.came, expected, "{format:?} {name}");
        assert!(answer.used.is_some(), "{format:?} {name}");
    }
    assert_eq!(came(Format::OpenRouter, "cut_inside"), Came::Cut);
    assert_eq!(came(Format::OpenRouter, "refused_inside"), Came::Refused);
}

#[test]
fn an_error_inside_a_success_is_an_error() {
    for format in KNOWN {
        assert_eq!(came(format, "failed"), Came::Unknown, "{format:?}");
        // Also beside a text that looks complete.
        for error in [json!({"code": 502, "message": "a"}), json!("a"), json!([])] {
            let mut body = body_of(format, "complete");
            body["error"] = error;
            assert_eq!(read(format, &body).came, Came::Unknown, "{format:?}");
        }
    }
    assert_eq!(
        came(Format::OpenRouter, "failed_beside_text"),
        Came::Unknown
    );
}

#[test]
fn only_the_sign_of_the_provider_makes_it_complete() {
    for format in KNOWN {
        for sign in [
            Value::Null,
            json!("new"),
            json!(1),
            json!("in_progress"),
            json!("tool_use"),
        ] {
            let mut body = body_of(format, "complete");
            match format {
                Format::OpenAi => body["status"] = sign,
                Format::Anthropic => body["stop_reason"] = sign,
                _ => body["choices"][0]["finish_reason"] = sign,
            }
            assert_eq!(read(format, &body).came, Came::Unknown, "{format:?}");
        }
    }
}

#[test]
fn a_use_that_cannot_be_right_is_unknown_and_not_nothing() {
    let bad = [
        json!(null),
        json!(-1),
        json!(0),
        json!(1.5),
        json!("60"),
        json!([]),
        json!({}),
        json!(true),
        json!(u64::MAX),
        json!(1e300),
    ];
    for format in ALL {
        let good = body_of(format, "complete");
        let (input, output) = use_fields(format);
        for value in &bad {
            for field in [input, output] {
                // Anthropic counts what came from the cache apart, so there can be nothing beside it.
                if (format, field, value) == (Format::Anthropic, input, &json!(0)) {
                    continue;
                }
                let mut body = good.clone();
                body["usage"][field] = value.clone();
                let answer = read(format, &body);
                assert_eq!(answer.used, None, "{format:?} {field} {value}");
                assert_eq!(answer.came, Came::Complete(TEXT.into()));
            }
            let mut body = good.clone();
            body["usage"] = value.clone();
            assert_eq!(read(format, &body).used, None, "{format:?} {value}");
        }
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove("usage");
        assert_eq!(read(format, &body).used, None, "{format:?}");
    }
}

#[test]
fn a_cache_that_cannot_be_right_is_unknown() {
    for (format, cached, written) in [
        (
            Format::OpenAi,
            "/usage/input_tokens_details/cached_tokens",
            "/usage/input_tokens_details/cache_write_tokens",
        ),
        (
            Format::Anthropic,
            "/usage/cache_read_input_tokens",
            "/usage/cache_creation_input_tokens",
        ),
        (
            Format::OpenRouter,
            "/usage/prompt_tokens_details/cached_tokens",
            "/usage/prompt_tokens_details/cache_write_tokens",
        ),
    ] {
        for field in [cached, written] {
            for value in [json!(-1), json!("5"), json!(0.5), json!(u64::MAX)] {
                let mut body = body_of(format, "complete");
                *body.pointer_mut(field).unwrap() = value.clone();
                assert_eq!(read(format, &body).used, None, "{format:?} {field} {value}");
            }
        }
        if format != Format::Anthropic {
            let mut body = body_of(format, "complete");
            *body.pointer_mut(cached).unwrap() = json!(3_501);
            assert_eq!(read(format, &body).used, None, "more than all of the input");
        }
        // Without a word about the cache, everything has the full price.
        let mut body = body_of(format, "complete");
        *body.pointer_mut(cached).unwrap() = Value::Null;
        *body.pointer_mut(written).unwrap() = Value::Null;
        let used = read(format, &body).used.unwrap();
        assert_eq!((used.cached, used.written), (0, 0));
    }
}

#[test]
fn a_cost_that_cannot_be_right_is_unknown_and_not_nothing() {
    let cost = |cost: Value, is_byok: bool| {
        let mut body = body_of(Format::OpenRouter, "complete");
        body["usage"]["cost"] = cost;
        body["usage"]["is_byok"] = json!(is_byok);
        read(Format::OpenRouter, &body).used.map(|used| used.cost)
    };
    assert_eq!(cost(json!(0.0000000001), false), Some(Some(1)));
    // Free, though the list has a price: the price of the list counts.
    assert_eq!(cost(json!(0), false), Some(Some(2 * COST)));
    // With a key of the user at the provider, only the fee stands there.
    assert_eq!(cost(json!(0.00000001), true), Some(Some(2 * COST)));
    for bad in [
        json!(-0.1),
        json!("0.1"),
        json!(1e300),
        json!([]),
        json!(true),
    ] {
        assert_eq!(cost(bad.clone(), false), None, "{bad}");
    }
}

#[test]
fn a_text_of_the_wrong_type_fits_nothing() {
    for format in ALL {
        for text in [json!(null), json!(5), json!([TEXT]), json!({"text": TEXT})] {
            let mut body = body_of(format, "complete");
            match format {
                Format::OpenAi => body["output"][1]["content"][0]["text"] = text,
                Format::Anthropic => body["content"][0]["text"] = text,
                _ => body["choices"][0]["message"]["content"] = text,
            }
            let answer = read(format, &body);
            assert_eq!(answer.came, Came::DoesNotFit, "{format:?}");
            assert!(answer.used.is_some());
        }
    }
}

#[test]
fn two_answers_are_none() {
    let mut body = body_of(Format::OpenRouter, "complete");
    let second = body["choices"][0].clone();
    body["choices"].as_array_mut().unwrap().push(second);
    assert_eq!(read(Format::OpenRouter, &body).came, Came::DoesNotFit);

    // Of two messages of OpenAI, one can be a word in between.
    let mut body = body_of(Format::OpenAi, "complete");
    let mut second = body["output"][1].clone();
    second["phase"] = json!("commentary");
    body["output"].as_array_mut().unwrap().push(second.clone());
    assert_eq!(
        read(Format::OpenAi, &body).came,
        Came::Complete(TEXT.into())
    );
    second["phase"] = json!("final_answer");
    body["output"].as_array_mut().unwrap().push(second);
    assert_eq!(
        read(Format::OpenAi, &body).came,
        Came::Complete(TEXT.repeat(2))
    );
}

#[test]
fn an_answer_that_is_broken_is_unknown() {
    let unknown = Answer {
        used: None,
        came: Came::Unknown,
    };
    let deep = "[".repeat(1_000_000);
    let nested = format!(
        r#"{{"usage":{}{}}}"#,
        "[".repeat(400_000),
        "]".repeat(400_000)
    );
    for format in ALL {
        let complete = body_of(format, "complete").to_string();
        let twice = complete.replacen('{', r#"{"usage":{"input_tokens":1,"output_tokens":1},"#, 1);
        let cut = &complete[..complete.len() - 1];
        for body in [
            "", "null", "[]", "5", "{}", "<html>", &deep, &nested, &twice, cut,
        ] {
            let answer = format.answer(body.as_bytes(), None);
            assert_eq!(answer, unknown, "{format:?} {body:.40}");
        }
        assert_eq!(format.answer(b"\xff\xfe{}", None), unknown);
    }
}

/// Puts each value at each place of each good answer.
#[test]
fn nothing_at_any_place_panics() {
    fn places(value: &Value, at: String, all: &mut Vec<String>) {
        match value {
            Value::Object(fields) => fields
                .iter()
                .for_each(|(k, v)| places(v, format!("{at}/{k}"), all)),
            Value::Array(list) => list
                .iter()
                .enumerate()
                .for_each(|(k, v)| places(v, format!("{at}/{k}"), all)),
            _ => {}
        }
        all.push(at);
    }
    let odd = [
        json!(null),
        json!([]),
        json!({}),
        json!(-1),
        json!(u64::MAX),
        json!(1e308),
        json!("\u{202e}\u{0}"),
        json!([[{}]]),
    ];
    for format in ALL {
        for name in ["complete", "refused", "failed", "models"] {
            let good = body_of(format, name);
            let mut all = vec![];
            places(&good, String::new(), &mut all);
            for (place, value) in all
                .iter()
                .flat_map(|place| odd.iter().map(move |v| (place, v)))
            {
                let mut body = good.clone();
                *body.pointer_mut(place).unwrap() = value.clone();
                if let Some(used) = read(format, &body).used {
                    assert!(used.input > 0 && used.output > 0);
                    assert!(
                        format == Format::Own || used.cost > Some(0),
                        "{place} {value}"
                    );
                }
                let body = body.to_string();
                let _ = format.models(body.as_bytes());
                for status in [200, 400, 402, 403, 429, 500] {
                    let _ = format.error(status, body.as_bytes());
                }
            }
        }
    }
}

/// The meaning of each error in the files.
fn meaning(format: Format, name: &str) -> Fault {
    let until = Some("2026-12-30T00:00:00Z".parse().unwrap());
    match (format, name) {
        (Format::OpenRouter, "openrouter_key_limit" | "openrouter_guardrail_budget") => {
            Fault::NoMoney { until }
        }
        (
            _,
            "billing_not_active"
            | "openrouter_credits"
            | "openrouter_workspace_budget"
            | "payment_required",
        )
        | (
            _,
            "credit_balance_exhausted"
            | "organization_spend_limit_exceeded"
            | "project_spend_limit_exceeded",
        )
        | (_, "api_key_spend_limit_exceeded" | "organization_usage_limit_exceeded")
        | (_, "billing_error" | "enforced_spend_limit_reached" | "contract_spend_limit_reached")
        | (_, "own limit" | "limit of a workspace") => Fault::NoMoney { until: None },
        (_, "slow_down" | "subscription_sharing_usage_limit_exceeded" | "ramp_limit_exceeded")
        | (_, "schema_compilation_rate_limit_exceeded")
        | (_, "openrouter_in_flight_budget" | "openrouter_guardrail_rate_limit") => Fault::Busy,
        (
            _,
            "server_is_overloaded"
            | "only a detail"
            | "overloaded_error"
            | "timed out"
            | "no provider",
        ) => Fault::Unknown,
        (_, "model_not_found" | "not_found_error" | "not_found") => Fault::ModelGone,
        (_, "wrong key" | "authentication_error" | "authentication") => Fault::KeyRefused,
        (_, "country" | "tier not allowed" | "permission_error" | "organization_on_hold")
        | (_, "subscription_sharing_user_not_eligible" | "subscription_sharing_invalid_user")
        | (_, "chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context") => {
            Fault::NotAllowed
        }
        (
            _,
            "refusal"
            | "content_policy_violation"
            | "misalignment_policy_violation"
            | "cyber_policy",
        ) => Fault::Refused,
        (_, "max_tokens_exceeded") => Fault::Cut,
        (_, "unsupported_parameter") => Fault::FieldRefused,
        (
            _,
            "context_length_exceeded"
            | "payload_too_large"
            | "request_too_large"
            | "weight_exceeds_budget",
        ) => Fault::TooLarge,
        (_, "invalid_prompt" | "too complex" | "flagged" | "region") => Fault::Other,
        _ => panic!("no meaning for {name}"),
    }
}

fn check_errors(is_mine: impl Fn(Fault) -> bool) {
    let mut count = 0;
    for format in KNOWN {
        for (name, error) in answers_of(format)["errors"].as_object().unwrap() {
            let expected = meaning(format, name);
            if is_mine(expected) {
                let status = error["status"].as_u64().unwrap() as u16;
                let body = error["body"].to_string();
                assert_eq!(
                    format.error(status, body.as_bytes()),
                    expected,
                    "{format:?} {name}"
                );
                count += 1;
            }
        }
    }
    assert!(count > 1);
}

#[test]
fn each_sign_of_no_money_is_known() {
    check_errors(|fault| matches!(fault, Fault::NoMoney { .. }));
    // The page of OpenAI: without a known code, the type can still say it.
    let body = br#"{"error":{"type":"insufficient_quota","code":"new"}}"#;
    assert_eq!(
        Format::OpenAi.error(429, body),
        Fault::NoMoney { until: None }
    );
}

#[test]
fn an_in_flight_402_is_a_short_wait() {
    check_errors(|fault| fault == Fault::Busy);
}

#[test]
fn each_other_error_is_known() {
    check_errors(|fault| !matches!(fault, Fault::NoMoney { .. } | Fault::Busy));
}

#[test]
fn an_error_without_a_readable_body_goes_by_its_status() {
    for format in ALL {
        for body in [
            "",
            "<html>",
            "[]",
            r#"{"error":"text"}"#,
            r#"{"error":{"code":[],"metadata":5}}"#,
            &"[".repeat(60_000),
        ] {
            for (status, expected) in [
                (400, Fault::Other),
                (401, Fault::KeyRefused),
                (402, Fault::NoMoney { until: None }),
                (404, Fault::ModelGone),
                (408, Fault::Unknown),
                (413, Fault::TooLarge),
                (429, Fault::Busy),
                (500, Fault::Unknown),
                (529, Fault::Unknown),
                (302, Fault::Unknown),
            ] {
                assert_eq!(
                    format.error(status, body.as_bytes()),
                    expected,
                    "{format:?} {status} {body:.40}"
                );
            }
        }
    }
}

#[test]
fn only_a_field_that_we_can_leave_out_is_worth_a_second_try() {
    let error = |status, code: &str, param: Value| {
        let body = json!({"error": {"code": code, "param": param}}).to_string();
        Format::OpenAi.error(status, body.as_bytes())
    };
    for code in ["unsupported_parameter", "unsupported_value"] {
        for param in [
            json!("reasoning.effort"),
            json!("prompt_cache_options"),
            json!("input[0].content[0].prompt_cache_breakpoint"),
            json!("service_tier"),
            Value::Null,
        ] {
            assert_eq!(error(400, code, param), Fault::FieldRefused);
        }
        for param in ["text.format", "max_output_tokens", "input"] {
            assert_eq!(error(400, code, json!(param)), Fault::Other);
        }
        // Something may have been done.
        assert_eq!(error(500, code, json!("reasoning")), Fault::Unknown);
    }
}

/// The names of `serde_json` for a part that is not read are fields like any other.
#[test]
fn an_error_with_a_field_twice_goes_by_its_status() {
    let body = br#"{"error":{"code":"slow_down","code":"credit_balance_exhausted"}}"#;
    assert_eq!(Format::OpenAi.error(429, body), Fault::Busy);
    let body = br#"{"error":{"$serde_json::private::RawValue":"{\"code\":\"credit_balance_exhausted\"}"}}"#;
    assert_eq!(Format::OpenAi.error(429, body), Fault::Busy);
}

fn models(format: Format, name: &str) -> Vec<Model> {
    let body = body_of(format, name).to_string();
    format.models(body.as_bytes()).unwrap()
}

#[test]
fn the_lists_of_models_say_who_can_stop_thinking() {
    let short = |format, name| -> Vec<(String, Thinking)> {
        models(format, name)
            .into_iter()
            .map(|m| (m.id, m.thinking))
            .collect()
    };
    let expected = |list: &[(&str, Thinking)]| -> Vec<(String, Thinking)> {
        list.iter()
            .map(|(id, thinking)| (id.to_string(), *thinking))
            .collect()
    };
    use Thinking::*;
    assert_eq!(
        short(Format::OpenAi, "models"),
        expected(&[
            ("gpt-6.2-sol", Low),
            ("gpt-6-luna", Off),
            ("gpt-4o", Unknown)
        ])
    );
    assert_eq!(
        short(Format::OpenAi, "models_of_the_plan"),
        expected(&[("gpt-6.2-sol", Low)])
    );
    assert_eq!(
        short(Format::Anthropic, "models"),
        expected(&[
            ("claude-sonnet-5-6", Low),
            ("claude-haiku-5-5", Off),
            ("claude-made-up", Unknown)
        ])
    );
    assert_eq!(
        short(Format::OpenRouter, "models"),
        expected(&[
            ("openai/gpt-6-luna", Off),
            ("made-up/peak", Low),
            ("openrouter/auto", Unknown),
            ("openai/gpt-4", Never)
        ])
    );
    assert_eq!(
        short(Format::Own, "models")[0],
        ("openai/gpt-6-luna".into(), Unknown)
    );
}

#[test]
fn a_model_that_nobody_knows_is_listed_asked_and_read() {
    for (format, entry) in [
        (Format::OpenAi, json!({"id": "omega-1", "object": "model"})),
        (Format::Anthropic, json!({"id": "omega-1", "type": "model"})),
        (
            Format::OpenRouter,
            json!({"id": "omega-1", "supported_parameters": ["max_tokens", "structured_outputs"]}),
        ),
        (Format::Own, json!({"id": "omega-1"})),
    ] {
        let list = json!({"data": [entry]}).to_string();
        let models = format.models(list.as_bytes()).unwrap();
        assert_eq!(models.len(), 1, "{format:?}");
        assert_eq!((models[0].id.as_str(), models[0].prices), ("omega-1", None));
        assert_eq!(models[0].thinking, Thinking::Unknown);
        let mut body = body_of(format, "complete");
        body["usage"]["cost"] = Value::Null;
        let answer = format.answer(body.to_string().as_bytes(), models[0].prices.as_ref());
        assert_eq!(answer.used, Some(Use { cost: None, ..USE }));
        assert_eq!(answer.came, Came::Complete(TEXT.into()));
    }
}

#[test]
fn a_list_says_how_long_a_request_can_be() {
    let long = |format| -> Vec<_> {
        let models = models(format, "models").into_iter();
        models
            .map(|m| (m.longest_input, m.longest_answer, m.answer_limit))
            .collect()
    };
    let claude = (Some(1_000_000), Some(128_000), "max_tokens");
    let unknown = (None, None, "max_tokens");
    assert_eq!(long(Format::Anthropic), [claude, claude, unknown]);
    assert_eq!(long(Format::OpenAi), [unknown; 3]);
    let expected = [
        (Some(1_050_000), Some(128_000), "max_tokens"),
        (None, None, "max_completion_tokens"),
        unknown,
        (Some(8_000), Some(4_096), "max_tokens"),
    ];
    assert_eq!(long(Format::OpenRouter), expected);
    // Nothing, as the example of Anthropic has it, is not a length.
    for odd in [json!(0), json!(-1), json!("5"), Value::Null] {
        let list = json!({"data": [{"id": "a", "max_input_tokens": odd, "max_tokens": odd}]});
        let model = &Format::Anthropic
            .models(list.to_string().as_bytes())
            .unwrap()[0];
        assert_eq!((model.longest_input, model.longest_answer), (None, None));
    }
}

#[test]
fn a_model_that_must_think_and_has_no_low_is_not_asked_for_it() {
    let mut body = body_of(Format::OpenRouter, "models");
    body["data"][1]["reasoning"]["supported_efforts"] = json!(["max", "high"]);
    let list = Format::OpenRouter
        .models(body.to_string().as_bytes())
        .unwrap();
    assert_eq!(list[1].thinking, Thinking::Unknown);
}

#[test]
fn thinking_can_cost_more_and_a_far_step_does_not_count() {
    let mut body = body_of(Format::OpenRouter, "models");
    let pricing = &mut body["data"][0]["pricing"];
    pricing["internal_reasoning"] = json!("0.000003");
    pricing["overrides"] =
        json!([{"min_unit_index": 200_000, "prompt": "0.5", "completion": "0.5"}]);
    let list = Format::OpenRouter
        .models(body.to_string().as_bytes())
        .unwrap();
    let luna = prices::of("gpt-6-luna").unwrap();
    assert_eq!(
        list[0].prices,
        Some(Prices {
            output: 3_000_000_000,
            ..luna
        })
    );
}

#[test]
fn the_highest_price_that_can_apply_counts() {
    let luna = prices::of("gpt-6-luna");
    let list = models(Format::OpenRouter, "models");
    assert_eq!(list[0].prices, luna);
    // The fee of the evening, the output above 50,000 tokens, and not what costs more above 200,000.
    let peak = Prices {
        input: 300_000_000,
        cached: 300_000_000,
        written: 300_000_000,
        output: 900_000_000,
        request: 2_000_000,
    };
    assert_eq!(list[1].prices, Some(peak));
    assert_eq!(list[2].prices, None, "a router has no price of its own");
    assert_eq!(models(Format::OpenAi, "models")[1].prices, luna);
    assert_eq!(
        models(Format::Anthropic, "models")[1].prices,
        luna,
        "Haiku 5.5 costs the same"
    );
    // An own server cannot say what it costs.
    assert!(
        models(Format::Own, "models")
            .iter()
            .all(|model| model.prices.is_none())
    );
}

#[test]
fn a_price_that_cannot_be_read_is_no_price() {
    for bad in [
        json!(null),
        json!("a"),
        json!("-0.1"),
        json!(0.1),
        json!("1e99"),
        json!(""),
    ] {
        for place in [
            "prompt",
            "completion",
            "request",
            "input_cache_read",
            "input_cache_write",
        ] {
            if bad.is_null() && !["prompt", "completion"].contains(&place) {
                continue;
            }
            let mut body = body_of(Format::OpenRouter, "models");
            body["data"][1]["pricing"][place] = bad.clone();
            let list = Format::OpenRouter
                .models(body.to_string().as_bytes())
                .unwrap();
            assert_eq!(list[1].prices, None, "{place} {bad}");
        }
        let mut body = body_of(Format::OpenRouter, "models");
        body["data"][1]["pricing"]["overrides"][1]["prompt"] = bad.clone();
        let list = Format::OpenRouter
            .models(body.to_string().as_bytes())
            .unwrap();
        assert_eq!(list[1].prices.is_none(), !bad.is_null(), "{bad}");
    }
}

#[test]
fn a_model_named_with_direction_marks() {
    let entry = |id: &str, name: &str| {
        let parameters = ["max_tokens", "structured_outputs"];
        json!({"id": id, "name": name, "supported_parameters": parameters})
    };
    let long = "a".repeat(201);
    let mut list = vec![
        entry("good", "Go\u{202e}od\u{0}\n one\u{200b}"),
        entry("ba\u{202e}d", "Bad"),
        entry("ba\nd", "Bad"),
        entry(" ", "Bad"),
        entry("", "Bad"),
        entry(&long, "Bad"),
        json!({"id": 5}),
        json!(null),
        entry("long", &long),
        entry("without", "\u{200b}"),
    ];
    list.extend((0..2_000).map(|n| entry(&format!("m{n}"), "a")));
    for format in [Format::OpenRouter, Format::Own] {
        let body = json!({"data": list}).to_string();
        let models = format.models(body.as_bytes()).unwrap();
        assert_eq!(models.len(), 1_000);
        let first: Vec<_> = models[..3]
            .iter()
            .map(|m| (m.id.as_str(), m.name.as_str()))
            .collect();
        assert_eq!(
            first,
            [
                ("good", "Good one"),
                ("long", &long[1..]),
                ("without", "without")
            ]
        );
    }
}

#[test]
fn a_broken_list_of_models_is_an_error() {
    for format in ALL {
        for body in ["", "[]", "{}", r#"{"data":5}"#, r#"{"data":[],"data":[]}"#] {
            assert!(format.models(body.as_bytes()).is_err(), "{format:?} {body}");
        }
        assert_eq!(format.models(br#"{"data":[]}"#), Ok(vec![]));
    }
}

#[test]
fn money_is_rounded_up_and_never_too_large() {
    let used = |input, output| Use {
        input,
        cached: 0,
        written: 0,
        output,
        cost: None,
    };
    let cheap = Prices {
        input: 1,
        cached: 1,
        written: 1,
        output: 1,
        request: 0,
    };
    assert_eq!(cheap.cost(&used(1, 1)), Some(1));
    assert_eq!(cheap.cost(&used(1, 1_000_000)), Some(2));
    assert_eq!(cheap.cost(&used(100_000, 900_000)), Some(1));
    let fee = Prices {
        request: 7,
        ..cheap
    };
    assert_eq!(fee.cost(&used(1, 1)), Some(8));
    // Above it the providers have other prices.
    assert_eq!(cheap.cost(&used(100_001, 1)), None);
    let most = Prices {
        input: u64::MAX,
        cached: u64::MAX,
        written: u64::MAX,
        output: u64::MAX,
        request: u64::MAX,
    };
    assert_eq!(most.cost(&used(100_000, u64::MAX)), None);
    let too_much_cache = Use {
        cached: 5,
        written: 5,
        ..used(9, 1)
    };
    assert_eq!(cheap.cost(&too_much_cache), None);
}

#[test]
fn dollars_are_read_without_losing_a_part() {
    for (dollars, expected) in [
        ("0", Some(0)),
        ("1", Some(1_000_000_000)),
        ("0.95", Some(950_000_000)),
        ("0.0000000001", Some(1)),
        ("1.0000000001", Some(1_000_000_001)),
        ("1.2e-5", Some(12_000)),
        ("1E-300", Some(1)),
        ("0e999999999", Some(0)),
        ("1e999999999", None),
        ("1e-99999999999999", None),
        ("99999999999999999999", None),
        ("-1", None),
        ("+1", None),
        ("-0", None),
        ("", None),
        (".", None),
        ("1.2.3", None),
        ("1e", None),
        ("NaN", None),
        ("inf", None),
        (" 1", None),
        ("١", None),
    ] {
        assert_eq!(billionths(dollars, 0), expected, "{dollars}");
    }
    // For one token, as the list of OpenRouter has it, to a million.
    assert_eq!(billionths("0.0000001", 6), Some(100_000_000));
    let long = format!("0.{}1", "0".repeat(1_000_000));
    assert_eq!(billionths(&long, 0), None);
}

/// https://developers.openai.com/api/docs/models/gpt-6-luna and
/// https://platform.claude.com/docs/en/models/haiku-5-5/overview, both on 2026-12-29.
#[test]
fn the_prices_are_those_of_the_pages() {
    let dollar = 1_000_000_000;
    let page = Prices {
        input: dollar / 10,
        cached: dollar / 100,
        written: dollar / 8,
        output: dollar / 2,
        request: 0,
    };
    assert_eq!(prices::CHECKED.to_string(), "2026-12-29");
    for id in ["gpt-6-luna", "claude-haiku-5-5"] {
        assert_eq!(prices::of(id), Some(page));
    }
    for id in [
        "",
        "gpt-6-luna-healthcare",
        "openai/gpt-6-luna",
        "GPT-6-LUNA",
    ] {
        assert_eq!(prices::of(id), None);
    }
}

#[test]
fn every_made_up_answer_names_its_page() {
    for format in KNOWN {
        let all = answers_of(format);
        assert!(all["about"].as_str().unwrap().contains("not recorded"));
        let errors = all["errors"].as_object().unwrap().values();
        let answers = all.as_object().unwrap().iter();
        let answers = answers.filter(|(name, _)| !["about", "errors"].contains(&name.as_str()));
        for answer in answers.map(|(_, answer)| answer).chain(errors) {
            assert!(
                answer["page"].as_str().unwrap().starts_with("https://"),
                "{answer}"
            );
        }
    }
}
