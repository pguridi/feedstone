# The AI framework: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (recommended) or superpowers:executing-plans.

**Status:** waits for the owner. Two questions in section 7.

**Goal and architecture:** a feature asks an AI through one gate in Rust. The gate knows what may leave, what it costs at most, and whether it was asked before. Steps 2 to 7 of section 12 of the design.

**Tech Stack:** as today. `keyring-core` and `apple-native-keyring-store` as approved with the sync. `aws-lc-rs` and `base64` become direct dependencies of core; both are in `Cargo.lock` already.

**Spec:** [the design](../specs/2026-12-29-ai-framework-design.md), called "the design" here, and `docs/security.md`.

**[trial]** marks what waits for the numbers of the trial of the ChatGPT way. Nothing else waits for it.

## 1. What you get

In Settings you connect an AI, choose a model and a limit, and see what was used. Nothing uses it yet: the first feature is labels (2b). So only local builds show these settings, and until Task 8 not even those.

## 2. Facts

Read on 2026-12-29 in the documents of the providers. No provider was called.

| | OpenAI: Responses [1] | Anthropic: Messages [2] | OpenRouter: Chat [3] |
|---|---|---|---|
| Address | `api.openai.com/v1/responses` | `api.anthropic.com/v1/messages` | `openrouter.ai/api/v1/chat/completions` |
| Key | `Authorization: Bearer` | the same, with `anthropic-version: 2026-10-21` | the same |
| Rules, then text | `developer` and `user` in `input` | `system` and `messages` | `system` and `user` in `messages` |
| Schema | `text.format`: `type`, `name`, `strict`, `schema` | `output_config.format`: `type`, `schema` | `response_format.json_schema`: `name`, `strict`, `schema` |
| Largest answer | `max_output_tokens` | `max_tokens`, required | `max_tokens` |
| Least thinking | `reasoning.effort: none`, or `low` where a model refuses that | `thinking: disabled`, or `effort: low` where a model refuses that | `reasoning.effort: none`, unless the list says `mandatory` |
| Complete when | `status: completed` | `stop_reason: end_turn` | `finish_reason: stop` |
| Not complete | `incomplete`, `failed`, a part `refusal` | `max_tokens`, `refusal`, `schema_enforcement_failed` and others | `length`, `content_filter`, `error` |
| Stream | `response.output_text.delta`, ends with `response.completed`, `.incomplete` or `.failed`; also `error` | `content_block_delta`, `message_delta` with the use so far, ends with `message_stop`; also `error` | parts with `delta`, one with `usage`, then `[DONE]`; comments begin with `:` |
| Input in `usage` | `input_tokens`, **with** what came from the cache | `input_tokens`, **without** it; add `cache_read_…` and `cache_creation_input_tokens` | `prompt_tokens`, with it; also `cost` in dollars |
| Output, thinking included | `output_tokens` | `output_tokens` | `completion_tokens` |
| Error | `error.code`, `error.param` | `error.type`, `error.details.error_code` | `error.code` is the status; `error.metadata.limit_source` |
| No money left | 429 with a code such as `credit_balance_exhausted` | 402, 429 `enforced_spend_limit_reached`, or 400 for a limit that the user set | 402, 403 for a budget |
| List of models | `/v1/models`: `data[].id`, no abilities and no prices | `/v1/models`: `data[]` with `capabilities`, at most 1,000 a page | `/api/v1/models`: abilities and prices, hundreds of KB |

**Limits of a schema**

- **OpenAI:** 1,000 enum values, and above 250 of them 15,000 characters together; 120,000 characters of names and values; 10 levels. Every field is required and every object is closed.
- **Anthropic:** no number for enum values, but "too complex" is a 400. No `maxItems`, `minimum` or `maximum`: they are a 400 too. Up to version 5.5, so also Haiku 5.5, **a value can come back with other capitals**, and at most 16 fields may be null or of two types. Many different schemas in a short time give a 429.
- **OpenRouter:** those of the provider behind it. Some take the schema only as a hint.
- **Ours:** 129 topics fit in all three. Ollama and LM Studio take `response_format` with a schema too [4].

**The ChatGPT plan** [5] differs: `stream: true` is a must, and `max_output_tokens` is refused. Its list of models has another form: `models[]` with `slug`, `display_name` and `visibility`. An error before the stream can be only `{"detail": …}`. ID tokens are signed with RS256. After the first sign-in the app has to show once that it uses the plan. **[trial]**: does it take `text.format`; what is used and reported; is `prompt_cache_options` taken.

**Money**

- **Writing to the cache costs 1.25 times the input price** at OpenAI and Anthropic.
- Haiku 5.5 costs five times as much for the whole request once the input is above 100,000 tokens.
- One model has different prices at different providers of OpenRouter. `provider.max_price` keeps the dearer ones out.
- GPT-6.2 and later put `instructions` **after** the text, so those are never cached.

Sources: [1] [schema](https://developers.openai.com/api/docs/guides/structured-outputs), [errors](https://developers.openai.com/api/docs/guides/error-codes), [cache](https://developers.openai.com/api/docs/guides/prompt-caching), [events](https://developers.openai.com/api/reference/resources/responses/streaming-events). [2] [schema](https://platform.claude.com/docs/en/build-with-claude/structured-outputs/schema-rules), [older models](https://platform.claude.com/docs/en/build-with-claude/structured-outputs/earlier-models), [errors](https://platform.claude.com/docs/en/api/errors), [stream](https://platform.claude.com/docs/en/build-with-claude/streaming), [Haiku 5.5](https://platform.claude.com/docs/en/models/haiku-5-5/overview). [3] [schema](https://openrouter.ai/docs/guides/features/structured-outputs), [errors](https://openrouter.ai/docs/api_reference/errors-and-debugging), [use](https://openrouter.ai/docs/guides/administration/usage-accounting), [price](https://openrouter.ai/docs/guides/routing/provider-selection). [4] [Ollama](https://docs.ollama.com/api/openai-compatibility), [LM Studio](https://lmstudio.ai/docs/developer/openai-compat/structured-output). [5] [Limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations), [errors](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery).

## 3. How it fits the code that exists

| There is | What this plan does with it |
|---|---|
| `fetch/server.rs` on `sync-fetcher`: address rules, no redirect, login kept out of errors | The choice of allowed addresses moves out of `ServerFetcher::with_names` into a function that both use. `Only`, `client`, `read`, `is_local` and `written_ip` are used as they are. One question at a time, one login for each sync and the limit of a day stay with the sync |
| `Question` and `Patient` in `desktop/src/dialogs.rs` | New questions are new variants. Sync adds its own, so neither waits for the other |
| `FeedInfo.private` and `at_home` | The gate asks the same two functions, `is_private` and `is_at_home` |
| `Store::article`: the text as the reader shows it | The gate reads that, without the box with the comment of another feed. `feed_id` says whose text it is, also for a loaded page |
| `Settings`, which the UI saves without a question | Limits and switches of the AI are **not** kept there, or a script could raise them |
| `Channel` | One function, `ai::is_offered(channel)`, true only for `Local`. Every command asks it, not only the UI |

**Nobody builds twice**

- **`Secrets` and the Keychain are Task 1 here,** as a small change of its own that goes first. Sync Task 4 then only uses them, and strikes them from its own list. If sync Task 4 has begun when this plan is approved, it is the other way round: Task 1 is struck, and Task 6 waits for sync Task 4. The coordinator decides that once, on the day of the approval.
- Task 3 waits until `sync-fetcher` is merged, Task 4 until `topics-core` is, because both change `replace.rs` and `address.rs`.
- **Migration 019 can only be merged after 017 and 018.** The database counts migrations by their place in the list, not by the number in the name. 018 belongs to sync Task 6, which is late. If Task 4 is ready first, it takes the next free number, and the sync takes the ones after it. That is free as long as neither is merged, and impossible afterwards.

**Where this plan differs from the design** (question 1)

| The design says | The problem | This plan |
|---|---|---|
| Reserve "the full price without cache" | Writing to the cache costs more, so this is not the most | The dearest of the input prices |
| The rules in `instructions` for the ChatGPT plan | The newest models put them last, and never cache them | A `developer` message at the beginning, which OpenAI allows too |
| 429 means wait | At OpenAI and Anthropic it can mean that no money is left | The connection stops until the user acts, as with a refused key |
| `ai_usage` has no feed, but a feed has a limit for each day | Nobody could count it | `ai_usage` has the feed, and forgets it after two days |
| Three tables | The limit in dollars is for all keys together and has no place | One more, with one row |
| Another person at a later sign-in is refused | Then nobody can change the account | "Use another ChatGPT account" forgets the client ID and registers anew |

## 4. The interface, and whether three features fit

```rust
// core/secrets.rs. It blocks, because macOS may ask the user.
pub struct Secret(String);                       // no Debug, no Serialize
pub enum SecretKind { SyncServer, Ai, AiSignIn }
pub struct SecretId { pub kind: SecretKind, pub place: String }   // place: all that locks it
pub trait Secrets: Send + Sync {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    fn delete(&self, id: &SecretId) -> Result<(), SecretError>;   // also Ok when there is none
}

// core/ai/schema.rs
pub enum Schema {
    Object(Vec<(&'static str, Schema)>), List { of: Box<Schema>, max: usize },
    OneOf(Vec<&'static str>), Text { max_chars: usize }, Number { min: u32, max: u32 },
}
pub fn read<T: DeserializeOwned>(&self, answer: &str) -> Result<T, DoesNotFit>;

// core/ai/job.rs
pub struct Job<'a> {
    pub kind: JobKind,                           // Labels, Summary, Digest, Test
    pub start: Start,                            // ByUser, Automatic
    pub articles: Vec<Uuid>, pub part: Part,     // TitleAndExcerpt, Whole
    pub payer: Option<Payer>,                    // the feed, and its most requests in a day
    pub rules: Rules, pub schema: &'a Schema,
    pub max_input: usize, pub max_answer: u32,   // bytes, tokens
    pub max_paid: u32,                           // for one key
    pub results: &'a dyn Results,
}
/// The only things in it that change are from lists of the app, never words of an article.
pub struct Rules { pub version: u32, pub text: &'static str, pub language: Option<Language>, pub topics: Vec<&'static str> }

// core/store/ai.rs, because SQL is only there
pub trait Results: Send + Sync {
    fn find(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<Found>;   // Known(json), DidNotFit, Open { paid }
    fn store(&self, tx: &Transaction, key: &Key, outcome: &Outcome) -> rusqlite::Result<()>;
}

// core/ai/gate.rs
pub async fn run<T: DeserializeOwned>(&self, job: &Job<'_>, permit: Option<Permit>) -> Result<Done<T>, No>;
pub struct Done<T> { pub value: T, pub sent: Vec<Uuid> }
pub enum No { Off, NotAllowed, LeftOut, Wait { until: Timestamp, why: Why }, NeedsUser(Why), AboveLimit { most: Amount }, Failed(Why) }
```

| | Labels | Summary | Digest |
|---|---|---|---|
| Articles, part | 1, title and excerpt | 1, whole | many, title and excerpt |
| Answer | `List` of `OneOf` the topics, `List` of `Text` | `Text` | `List` of points, each with a topic, `Text` and `Number`s |
| Pays | the feed, twice for a text | nobody's limit when by hand | no feed: several are in it |
| Start | automatic | by hand, or for a feed | by hand, or daily |

**All three fit. What they asked of the interface:**

- **Digest:** articles are numbered in the request, and `Number` is the place in `sent`. With IDs as an enum, each digest would be a new schema, which Anthropic limits. The feature checks each number and makes the link. An article that may not leave is left out; `NotAllowed` comes only when none is left.
- **Digest:** its rules name the user's topics. That is allowed today in `docs/security.md`, and is why `Rules` has `topics` and no free text.
- **Summary:** somebody waits for it. It comes whole, not word by word, because the check needs all of it. If that feels slow, a stream can be added later without changing `Job`.
- **Summary:** a long article is cut at `max_input`, and the text says to the AI that it was cut.
- **Labels:** the topics are first in the request and always the same, so they are cached. Where the confidence of a label comes from stays with 2b.

## 5. Security

The text for `docs/security.md` in section 10 of the design is approved, and goes in with Task 6, before anything can be connected.

| Threat | Defence | Hostile test cases |
|---|---|---|
| A key goes elsewhere | One confirmed address for each fetcher, no redirect, no `Debug` | `no_redirect_gets_the_key` (301, 302, 303, 307, 308), `no_error_or_log_has_the_key`, `each_token_goes_only_to_its_address` |
| A server at home, or another in its place | The rule of the sync: `http` only for private addresses, checked at the connection | `http_is_refused_for_a_public_address`, `this_computer_is_only_loopback` |
| A private article leaves | The gate reads the feed's switch in the same transaction as the text, and again just before sending | `a_private_article_goes_only_to_this_computer`, `made_private_while_it_waits`, `turned_off_while_it_waits`, `a_private_feed_added_later_is_not_sent`, `a_newspaper_text_loaded_for_a_private_feed_is_private` |
| An address with a token stands in the text itself | Of each web address in what is sent, only the host stays (question 2) | `no_address_is_sent`, also written without `https://` |
| An article gives orders | One JSON string in the user's message, no tools, a closed schema | `orders_stay_in_the_string`, `a_text_that_closes_the_string`, `a_text_that_imitates_the_rules` |
| An answer attacks us | 1 MB, 2 minutes, our own check. Names of models are plain text, at most 1,000 with 200 characters | `two_answers_in_one`, `a_field_twice`, `an_answer_that_never_ends`, `a_model_named_with_direction_marks` |
| It costs more than agreed | Reserve, then send. The client repeats nothing | `two_at_once_do_not_pass_the_limit`, `a_crash_keeps_the_reservation`, `a_repeat_reserves_again`, `a_server_that_reports_no_use_is_counted`, `a_clock_set_back_gives_no_new_month` |
| One feed uses up the budget | `Payer` and `max_paid` | `a_loud_feed_stops_at_its_share`, `one_feed_cannot_pause_a_job` |
| A script in the UI spends or connects | A native question for each such step, "No" as default. Lowering needs none | `each_of_these_asks` for every row of Task 6, `a_refused_question_changes_nothing`, `other_channels_refuse_every_command` |
| Somebody else answers the sign-in | PKCE, `state`, one path, one answer, the ID token checked | those of section 11 of the design, `a_token_signed_otherwise` (`none`, HS256) |

## 6. Tasks

Each can be reviewed and merged alone, and changes nothing for the user before Task 8, and then only in local builds. Tests come first and use only servers on this computer. The hostile cases of section 5 belong to the task that builds the defence.

```
1 secrets ─────────────────────────┐
2 formats ─────────────┐           │
3 fetcher ─────────────┼─> 5 gate ─┴─> 6 connections ──> 7 sign-ins ──> 8 settings ──> 9 the whole
4 ledger (019) ────────┘
```

1 to 4 can go side by side.

- [ ] **Task 1: Secrets.** `core/src/secrets.rs` with the trait and `InMemory`, which can be told to fail, for tests; `desktop/src/secrets.rs` with the Keychain, on other systems an error. The service name is the identifier of the app, so stable, dev and local never read each other's. `place` for an AI is provider, address and way of paying. Errors are codes: `Denied`, `Unavailable`. No test opens a real Keychain; the owner tries it by hand with an example program. Tests: `a_secret_is_replaced_whole`, `deleting_nothing_is_fine`, `another_place_has_another_secret`, `each_channel_has_its_own_service`.

- [ ] **Task 2: Formats and the schema.** `core/src/ai/{mod,schema,prices}.rs` and `ai/format/{mod,responses,messages,chat}.rs`, all without network. Each format has `request`, `answer`, `models` and `error`; `responses` also reads a stream.
  - Only the ChatGPT plan is asked with a stream, because it must. The others answer whole, and `max_answer` ends them.
  - A `Schema` that breaks a limit of section 2, or has two values that differ only in capitals, is a failing test and never sent. For Anthropic the numbers and lengths stay out of the schema, and our check has them. `OneOf` is compared without capitals and gives our own spelling.
  - `Use { input, cached, written, output, cost }` means the same for all three.
  - OpenAI: the cache is marked by hand after the rules, so that the articles are not written to it; only for models of our list. Anthropic: `cache_control` at the rules. OpenRouter: `max_price`, `data_collection: deny`, `require_parameters: true`; the list is asked with `supported_parameters=structured_outputs`. Own address: the schema also stands in the rules, and nothing about thinking is sent.
  - Prices of `gpt-6-luna` and `claude-haiku-5-5`, with their date, as whole billionths of a dollar. Prices are rounded up.
  - Recorded answers in `core/tests/it/ai/`, made from the documents and marked so, until Task 9 has real ones. Tests: `reads_the_answers_of_all_three`, `the_cache_is_counted_once`, `a_topic_with_other_capitals_is_ours`, `an_error_inside_a_success_is_an_error`, `a_stream_without_its_end_is_no_answer`, `a_stream_cut_at_every_byte`, `no_money_is_not_too_many_requests`, `all_topics_fit_every_provider`.

- [ ] **Task 3: The fetcher with a key.** `core/src/fetch/key.rs`; the rule for addresses moves from `server.rs` to `address.rs`. `KeyFetcher::new(address, reach, secret)` with `Reach { Public, Home, ThisComputer }`, `ask(path, headers, body, limits)`, and `ask_in_parts`, which gives each part to a function that can stop it. `ThisComputer` is loopback only, also with `https`. `retry-after` and a time to reset are read, at most a day. The tests of `server.rs` stay unchanged. Tests: `several_requests_run_at_once`, `stopping_closes_the_connection`, and those of section 5.

- [ ] **Task 4: The ledger.** `core/src/store/ai.rs` and `sql/019_ai.sql`: `ai_connection` (provider, address, way of paying, reach, state, pause, failures, limit in tokens), `ai_choice` (job, connection, model, automatic, failures in a row with their feeds, pause), `ai_usage` (day, time, connection, job, model, feed, tokens, cost, reserved or settled), `ai_budget` (one row: dollars, 5 at first; whether the ChatGPT plan may work in the background). `subscription.ai_allowed`, 0 at first.
  - The day is that of the user and comes from `desktop`, as for Home. A month also counts what lies after today.
  - `reserve` looks at the limit and writes in one transaction. A reservation stays until it is settled, also after a restart. Rows go after 400 days.
  - `ai_allowed` goes back to 0 when a feed is made private, removed or replaced. When two addresses are merged it stays only if both had it.
  - `text_for_ai(article, part, reach)` gives title, text and feed, or says no.
  - Tests: `a_month_begins_where_the_user_is`, `a_reservation_survives_a_restart`, `the_feed_is_forgotten_after_two_days`, `followed_again_is_not_allowed`, `a_replacement_is_not_allowed`, `a_merge_keeps_the_stricter_one`, `nothing_of_the_ai_is_exported`.

- [ ] **Task 5: The gate.** `core/src/ai/{gate,job}.rs`: the seven steps of section 6 of the design, in that order, against a made-up provider. The key of a result is the SHA-256 of text, model, rules, schema and language.
  - **Most cost:** one token for each byte of the whole request and 1,000 on top, because providers add words of their own, at the dearest input price; and `max_answer`. A request has at most 90,000 bytes, which keeps it below the higher price of section 2. For the ChatGPT plan 10,000 tokens for the answer **[trial]**.
  - **Given back** only when nothing can have been used: no connection, or a refusal with 400, 401, 402, 403, 404, 413 or 429 before an answer began. After anything else without a report of use, the larger of the reservation and our count stays.
  - **Counted by us:** a token for each 4 bytes, both ways. For an own server the larger number holds.
  - Every request that may have cost something is told to `Results`, so that `max_paid` also counts failures.
  - `Permit` is good for one request and at most the amount that was shown.
  - Waits: 1 minute, then twice as long, at most a day; the ChatGPT plan begins with an hour.
  - Tests: one for each step that shows that nothing was sent, `two_equal_jobs_pay_once`, `after_waiting_for_a_place_it_is_checked_again`, `did_not_fit_twice_is_not_asked_again`, `twenty_in_a_row_from_five_feeds_pause_the_job`, `a_permit_works_once`, `a_digest_leaves_out_what_may_not_leave`.

- [ ] **Task 6: Connections with a key.** `core/src/ai/connect.rs`, `desktop/src/ai.rs`. Commands: `aiStatus`, `connectAi`, `disconnectAi`, `aiModels`, `testAi`, `chooseAiModel`, `setAiAutomatic`, `setAiInBackground`, `setAiLimit`, `setFeedAi`. The key goes in and never comes out, and an address with a login is refused. After a 404 for the list below an own address, the same with `/v1` is suggested. An own address on the internet, and a model of a known provider without a price, need a limit in tokens first. `docs/security.md` gets the approved text.
  - **These ask:** connecting; automatic work; another connection or model for an automatic job, with the names of the private feeds that go along; the plan in the background; a private feed; a higher limit; a request above it. Names of feeds in a question are plain text, at most 5, then "and 12 others".
  - Tests: `another_address_erases_the_key`, `a_key_that_was_not_stored_makes_no_connection`, `a_model_without_a_price_needs_a_limit`, `disconnecting_stops_what_waits`, `the_test_sends_no_article`, `a_model_that_is_gone_stops_its_jobs`, `status_has_no_secret`.

- [ ] **Task 7: The two sign-ins.** `core/src/ai/sign_in/{mod,chatgpt,openrouter}.rs` builds addresses and reads answers; `core/src/ai/tokens.rs` renews; `desktop/src/sign_in.rs` has the listener and the browser. Commands: `signInAi`, `cancelAiSignIn`.
  - ChatGPT: `127.0.0.1` and the path `/auth/callback`; the addresses for sign-in, tokens, renewal, end of session and `jwks.json` are fixed in the code. Signature with `aws-lc-rs`, RS256 only. The second Keychain entry has client ID, installation (`urn:uuid:` and a UUIDv4) and `sub`.
  - Tokens are renewed 5 minutes before their end, but not before `earliest_refresh_at`, and once after a 401.
  - Disconnecting goes in the order of section 5 of the design. When OpenAI did not end the session, the user is told.
  - OpenRouter: `localhost`, so the listener takes the same port on `127.0.0.1` and `::1`, or another program could answer on the other one; `state`, `key_label=feedstone` and `limit` with the dollars of the month. The user can change that limit there, so ours holds too.
  - OpenAI's codes, such as `subscription_sharing_user_not_eligible`, become ours. An unknown one is "the provider refused".
  - Can be built before the trial ends, but is merged after it. If the plan takes no schema, the rules ask for JSON, and the check of the gate decides **[trial]**.
  - Tests: section 11 of the design, `another_account_registers_anew`, `cancel_frees_the_port`, `both_loopback_addresses_are_ours`, `a_second_sign_in_ends_the_first`.

- [ ] **Task 8: Settings.** `ui/src/settings/Ai.tsx` with its parts, the switch in the menu of a private feed, samples, and three languages. Connections with their state; model for each job; limits; use of this month and today, "about" where it is; what waits and why. After the first ChatGPT sign-in "You're using your ChatGPT plan", with "Got it"; later "Using ChatGPT plan" and "Manage usage". While no job exists, the choice for each job is not shown. Tests: `only_local_builds_have_it`, `the_key_field_is_emptied`, `cancel_is_always_there`, `each_reason_has_words_and_a_way_out`, keyboard only, the largest letters at 640 by 480.

- [ ] **Task 9: The whole.** With a made-up provider: a month of 1,000 articles a day, with failures, restarts and a changed clock. What was spent never passes the limit, and nothing is paid twice except what a crash allows. Then by hand, by the owner: each sign-in and one request for each connection. Their answers replace the made-up ones, without IDs. Compare our count with the provider's and correct the numbers of Task 5. Update design, glossary ("Connection", "Job", "Gate"), decisions and roadmap.

**Review focus:** the Mac sleeps during a request or a sign-in; macOS asks for the Keychain and the user says no; the local server is off when the app starts; a key is replaced while requests run; the month changes during a request. Their tests: in Task 5 `sleep_ends_a_request_and_keeps_its_reservation` and `a_request_counts_in_the_month_of_its_start`; in Task 6 `a_refused_keychain_waits_for_the_user`, `a_local_server_that_is_off_is_asked_later` and `a_replaced_key_stops_requests_with_the_old_one`; in Task 7 `sleep_does_not_lengthen_a_sign_in`.

## 7. Questions for the owner

"Yes" accepts the recommendation with its price.

1. **Do you approve the six differences from the design in section 3?** *Recommended: yes.* The price: a little less fits under a limit at the same time, because more is reserved. The database knows for two days which feed paid for a request. And someone who can use your Mac can connect another ChatGPT account in place of yours, after a question.
2. **Shall every web address in a text that is sent be cut down to its host?** *Recommended: yes*, because the text of a private feed can hold a link with your token. The price: the AI sees `github.com` and not which project, so an article that is mostly links gives poorer labels and summaries. `docs/security.md` gets one more sentence that says it.
