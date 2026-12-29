# The AI framework: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (recommended) or superpowers:executing-plans.

**Status:** approved by the owner on 2026-12-29, with both answers of section 7. The trial of the ChatGPT way is postponed, because the owner has no OpenAI account now.

**Goal and architecture:** a feature asks an AI through one gate in Rust. The gate knows what may leave, what it costs at most, and whether it was asked before. Steps 2 to 7 of section 12 of the design.

**Tech Stack:** as today. `security-framework` for the Keychain, only on macOS; it is in `Cargo.lock` already. `aws-lc-rs` and `base64` become direct dependencies of core; both are in `Cargo.lock` already.

**Spec:** [the design](../specs/2026-12-29-ai-framework-design.md), called "the design" here, and `docs/security.md`.

**[trial]** marks what waits for the trial of the ChatGPT way.

## 1. What you get

In Settings you connect an AI, choose a model and a limit, and see what was used. Nothing uses it before the labels (2b), so only local builds show it, from Task 8 on.

## 2. Facts

From the documents of the providers, 2026-12-29. No provider was called.

| | OpenAI: Responses [1] | Anthropic: Messages [2] | OpenRouter: Chat [3] |
|---|---|---|---|
| Address; key as `Authorization: Bearer` | `api.openai.com/v1/responses` | `api.anthropic.com/v1/messages`, with `anthropic-version: 2026-10-21` | `openrouter.ai/api/v1/chat/completions` |
| Rules, then text | `developer` and `user` in `input` | `system` and `messages` | `system` and `user` in `messages` |
| Schema | `text.format`: `type`, `name`, `strict`, `schema` | `output_config.format`: `type`, `schema` | `response_format.json_schema`: `name`, `strict`, `schema` |
| Largest answer, with thinking | `max_output_tokens` | `max_tokens`, required | `max_tokens`, or `max_completion_tokens` for a model whose list has only that |
| Least thinking | `reasoning.effort: none`, or `low` where a model refuses that | `thinking: disabled`, or `effort: low` where a model refuses that | `reasoning.effort: none`, unless the list says `mandatory` |
| Complete when | `status: completed` | `stop_reason: end_turn` | `finish_reason: stop` |
| Cut or refused | `incomplete`, a part `refusal` | `max_tokens`, `model_context_window_exceeded`, `refusal` | `length`, `content_filter`, or status 400 with `max_tokens_exceeded` |
| Input in `usage` | `input_tokens`, **with** what came from the cache | `input_tokens`, **without** it; add `cache_read_…` and `cache_creation_input_tokens` | `prompt_tokens`, with it; also `cost` in dollars |
| No money | 429 with `credit_balance_exhausted`, `organization_spend_limit_exceeded`, `project_spend_limit_exceeded`, `api_key_spend_limit_exceeded`, `organization_usage_limit_exceeded` or `billing_not_active`; without a known code, the type `insufficient_quota` | 402; 429 with `enforced_spend_limit_reached` or `contract_spend_limit_reached`; 400 whose message begins with "You have reached your specified" | `error.metadata.limit_source`: `openrouter_credits`, `openrouter_key_limit`, `openrouter_guardrail_budget`, `openrouter_workspace_budget`; often with `resets_at` |

At OpenRouter an error can come with status 200, a 403 can mean a budget or one flagged article, and a 402 with `openrouter_in_flight_budget` is only a short wait.

**Limits of a schema**

- **OpenAI:** 1,000 enum values, and above 250 of them 15,000 characters together; 120,000 characters with the names of the fields; 5,000 fields; 10 levels. Every field is required and every object is closed.
- **Anthropic:** no `maxItems`, `minimum` or `maximum`. Many different schemas in a short time give a 429. Up to version 5.5, so also Haiku 5.5, **a value can come back with other capitals**, and at most 16 fields may be null or of two types. Whether our 129 topics are "too complex", only the first real request tells.
- **OpenRouter:** those of the provider behind it. Some take the schema only as a hint.
- **Ollama and LM Studio** [4] take it like OpenRouter.

**The ChatGPT plan** [5] uses Responses, but `stream: true` is a must and `max_output_tokens` is refused. The text comes in `response.output_text.delta`; the end is `response.completed`, `.incomplete`, `.failed` or `error`. Its list of models has another form, which Task 2 reads too: `slug`, `display_name`, `visibility`. An error before the stream can be only `{"detail": …}`. ID tokens are signed with RS256. **[trial]**: does it take `text.format`; what is used and reported; is `prompt_cache_options` taken.

**Money**

- **Writing to the cache costs 1.25 times the input price** at OpenAI and Anthropic. Still, labels cost about 3 to 5 dollars a month with the cache and 10 to 16 without.
- Haiku 5.5 costs five times as much above 100,000 tokens of input, and GPT-6 Luna twice as much above 272,000.
- **What makes a request dearer without being asked for:** at OpenAI the tier that the project chose, up to twice the price, so we send `service_tier: default`; at Anthropic a workspace that keeps its requests in one country, 1.1 times.
- At OpenRouter a model's price depends on provider, hour and length, sometimes with a fee for each request.
- GPT-6.2 and later put `instructions` **after** the text, so those are never cached.

Sources: [1] [schema](https://developers.openai.com/api/docs/guides/structured-outputs), [errors](https://developers.openai.com/api/docs/guides/error-codes), [cache](https://developers.openai.com/api/docs/guides/prompt-caching), [thinking](https://developers.openai.com/api/docs/guides/reasoning), [events](https://developers.openai.com/api/reference/resources/responses/streaming-events). [2] [schema](https://platform.claude.com/docs/en/build-with-claude/structured-outputs/schema-rules), [older models](https://platform.claude.com/docs/en/build-with-claude/structured-outputs/earlier-models), [errors](https://platform.claude.com/docs/en/api/errors), [limits](https://platform.claude.com/docs/en/api/rate-limits), [Haiku 5.5](https://platform.claude.com/docs/en/models/haiku-5-5/overview). [3] [schema](https://openrouter.ai/docs/guides/features/structured-outputs), [errors](https://openrouter.ai/docs/api_reference/errors-and-debugging), [limits](https://openrouter.ai/docs/api_reference/limits), [price](https://openrouter.ai/docs/guides/routing/provider-selection). [4] [Ollama](https://docs.ollama.com/api/openai-compatibility), [LM Studio](https://lmstudio.ai/docs/developer/openai-compat/structured-output). [5] [Limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations), [errors](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery), [accounts](https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions).

## 3. How it fits the code that exists

| There is | What this plan does with it |
|---|---|
| `fetch/server.rs` on `sync-fetcher`: address rules, no redirect, login kept out of errors | The choice of allowed addresses moves out of `ServerFetcher::with_names` into a function that both use. `read` drops the body of an error, where the codes are, so `read_body` is used for errors too |
| `Question` in `desktop/src/dialogs.rs` | New variants. Sync adds its own, so neither waits for the other |
| `Store::article` | It does not read all in one transaction. `text_for_ai` does, with `stored` and `combine` below it, and without the box with the comment of another feed. `feed_id` says whose text it is, also for a loaded page. It gives the text only with the permission for it (Task 4) |
| `Settings`, which the UI saves without a question | Limits and switches of the AI are **not** kept there, or a script could raise them |
| `Channel` | One function, `ai::is_offered(channel)`, true only for `Local`. Every command asks it, not only the UI |

**Nobody builds twice**

- **`Secrets` and the Keychain are Task 1 here,** and sync Task 4 only uses them.
- Task 3 waits until `sync-fetcher` is merged, Task 4 until `topics-core` is, because both change `replace.rs` and `address.rs`.

**The migration `ai`**, 019 when all goes as planned

- **It is merged together with Task 6,** because it can never change once a dev app has run it.
- It comes after 017 and 018, because the database counts places in the list. If it is ready first, it swaps numbers with them.
- An older app refuses the newer database. After this merge nobody goes back without the backup.

## 4. The interface

Only what the test and the labels need.

```rust
// core/secrets.rs. It blocks, because macOS may ask the user.
pub struct Secret(String);                       // no Debug, no Serialize
pub enum SecretKind { SyncServer, Ai, AiSignIn }
pub struct SecretId { kind: SecretKind, place: String }           // place: all that locks it
// SecretId::new(kind, place) and Secret::new(text) give None for what cannot be one.
pub trait Secrets: Send + Sync {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;   // after an error the old one can be gone
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    fn delete(&self, id: &SecretId) -> Result<(), SecretError>;   // also Ok when there is none
}

// desktop/secrets.rs. The only way in: one call after the other, in the order of `run`.
impl SecretStore { pub fn run<T, E: From<SecretError>>(&self, work: impl FnOnce(&dyn Secrets) -> Result<T, E>) -> impl Future<…>; }

// core/ai/schema.rs
pub enum Schema {
    Object(Vec<(&'static str, Schema)>), List { of: Box<Schema>, max: usize },
    OneOf(Vec<&'static str>), Text { max_chars: usize },
}
pub fn read<T: DeserializeOwned>(&self, answer: &str) -> Result<T, DoesNotFit>;

// core/ai/job.rs. `Rules` is in core/ai/mod.rs, because the formats need it.
pub struct Job<'a> {
    pub kind: JobKind,                           // Test, Labels
    pub start: Start,                            // ByUser, Automatic
    pub articles: Vec<Uuid>,                     // none for the test, one for labels
    pub payer: Option<Payer>,                    // the feed, and its most requests in a day
    pub rules: Rules, pub schema: &'a Schema,
    pub max_input: usize, pub max_answer: u32,   // bytes, tokens without thinking
    pub max_paid: u32,                           // for one key
    pub results: &'a dyn Results,
}
/// The only thing in it that changes is from a list of the app, never words of an article.
pub struct Rules { pub version: u32, pub text: &'static str, pub topics: Vec<&'static str> }

// core/store/ai.rs, because SQL is only there
pub enum Found { Known(String), Final, Open { paid: u32, unknown: u32, last: Option<Timestamp> } }
pub enum Outcome { Fits(String), DoesNotFit, Cut, Refused }
pub trait Results: Send + Sync {
    fn find(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<Found>;
    /// Before sending. Until `finish`, it counts as paid and unknown.
    fn begin(&self, tx: &Transaction, key: &Key, now: Timestamp) -> rusqlite::Result<()>;
    /// `None`: nothing was used, so it does not count.
    fn finish(&self, tx: &Transaction, key: &Key, outcome: Option<&Outcome>) -> rusqlite::Result<()>;
    /// There will be no answer. One that is known stays.
    fn end(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<()>;
}

// core/ai/gate.rs
pub async fn run<T: DeserializeOwned>(&self, job: &Job<'_>, permit: Option<Permit>) -> Result<T, No>;
pub enum No { Off, NotAllowed, LeftOut, Wait { until: Timestamp, why: Why }, NeedsUser(Why), AboveLimit { most: Amount }, Failed(Why),
    NoWords }                                    // it has no words yet, and they can still come. `LeftOut` is for ever
/// For whoever sleeps until `Wait.until`: `changed()` returns when a wait ended early. Take it before asking.
pub fn ended_waits(&self) -> watch::Receiver<()>;
```

**A summary and the digest fit too.** They only add to it:

| | Labels | Summary | Digest |
|---|---|---|---|
| Asks | one article, title and excerpt | one article, whole | many, title and excerpt |
| Answer | a list of topics, a list of words | a text | a list of points with topic, text and numbers |
| Adds | nothing | the whole text as a choice; the language of the answer, also in the key | numbers in `Schema`; which articles were sent |

The digest numbers its articles, because with IDs as an enum each digest would be a new schema, which Anthropic limits.

## 5. Security

The approved text for `docs/security.md` goes in with Task 6, before anything can be connected, with the text of question 2.

**Addresses in a text that is sent** are shortened, in the title too, for every AI:

- **Private feeds and feeds at home:** only the host stays. A word counts as an address also without `https://`, when a dot, a port or `localhost` stands before its first `/`, `?` or `#`. So `node.js/express` becomes `node.js`.
- **All others:** login, query and fragment go, and the path stays. Only what begins with a scheme such as `https://` or with `www.` counts, so `node.js/express` stays.

The tests of section 11 of the design hold too and are not repeated here.

| Threat | Defence | More hostile tests |
|---|---|---|
| A key goes elsewhere | One confirmed address for each fetcher, no redirect, no `Debug` | `no_redirect_gets_the_key` (301, 302, 303, 307, 308) |
| A private article leaves | The gate reads the feed's switch in one transaction with the text, and again just before sending | `a_private_article_goes_only_to_this_computer`, `a_newspaper_text_loaded_for_a_private_feed_is_private` |
| A token in an address in the text | Shortened as above | `a_private_text_keeps_only_hosts` (no scheme, other schemes, a port, invisible characters), `a_public_text_keeps_the_path`, `words_with_a_slash_stay_in_public_texts` |
| An answer attacks us | 1 MB, 2 minutes, our own check. Names of models are plain text, at most 1,000 with 200 characters | `a_field_twice`, `an_answer_that_never_ends`, `a_model_named_with_direction_marks` |
| It costs more than agreed | Reserve and count, then send. The client repeats nothing | `a_crash_counts_as_paid` (at each step), `connecting_again_gives_no_new_limit` |
| One article or feed stops the AI, or uses it up | `Payer` and `max_paid`. A refusal without a known reason concerns only the article | `a_flagged_article_stops_only_itself`, `a_loud_feed_stops_at_its_share`, `one_feed_cannot_pause_a_job` |
| A script in the UI spends or connects | A native question for each such step, "No" as default. Lowering needs none | `each_of_these_asks` for every question of Tasks 6 and 7, `a_refused_question_changes_nothing`, `other_channels_refuse_every_command` |
| Somebody else answers the sign-in | PKCE, `state`, one path, one answer, the ID token checked | `a_token_signed_otherwise` (`none`, HS256) |

## 6. Tasks

Each is reviewed alone, and merged alone except 4 to 6: each of these has a pull request onto the branch of the one before, only the last goes to `develop`, and `develop` is merged into the branch of Task 4 often. Nothing is visible before Task 8. Tests use only servers on this computer. Those of section 5 belong to the task that builds the defence.

**Order:** 1 to 4 side by side; 5 needs 2, 3 and 4; 6 needs 1 and 5; then 7, 8 and 9.

- [x] **Task 1: Secrets.** `core/src/secrets.rs` with the trait and `InMemory`, which can be told to fail, for tests; `desktop/src/secrets.rs` with the Keychain, on other systems an error. The service name is the identifier of the app. `place` for an AI is provider, address and way of paying. Errors: `Denied`, `Unavailable`. No test opens a real Keychain; the owner tries it with an example program. Tests: `a_secret_is_replaced_whole`, `deleting_nothing_is_fine`, `another_place_has_another_secret`, `each_channel_has_its_own_service`.
  - **Built:** a secret has 1 byte to 64 KB, a `place` 1 to 2,000 bytes without control characters. An entry in the Keychain that is no text, empty, longer or damaged counts as none, so the user enters it again.
  - `Denied` is a "no" of the user or a locked Keychain. `Unavailable` is a Keychain that is broken or missing.
  - **Replacing deletes first and then adds,** so macOS asks nothing about the old secret, and the new entry belongs to the app of now. The price: when adding fails, the old secret is gone too. `InMemory` does the same when told to fail. So after a failed `set` the connection waits for the user.
  - **`SecretStore::run` is the only way in.** Calls run one after the other, in the order in which `run` was called, also when nobody waits for the answer any more. A question of macOS that stays open holds up only what needs the Keychain.
  - **What Tasks 6 and 7, and Task 4 of the sync, must do:** disconnecting first marks the connection as disconnected in the database and then calls `run` with `delete`. Whoever stores a secret after waiting for something else, such as renewed tokens, looks at that mark and calls `set` inside the same `run`. Then nothing comes back after a disconnect. Core uses `&dyn Secrets` only in functions that are not async, which `desktop` calls inside `run`.
  - **Memory is not wiped.** The page, the HTTP client and macOS hold copies that we cannot reach.
  - **After each update macOS asks again** when a secret is read, until Apple signs the app, because an ad hoc signature changes with every build. Replacing and deleting should not ask. Both are from the documents and the source of Apple; the example shows them: `cargo run -p feedstone-desktop --example secrets`.

- [x] **Task 2: Formats and the schema.** `core/src/ai/{mod,schema,prices}.rs` and `ai/format/{mod,responses,messages,chat}.rs`, all without network. Each format has `request`, `answer`, `models` and `error`. Answers come whole.
  - **One schema for all.** Numbers and lengths are never in it, because OpenRouter can pass it on to Anthropic; our check has them. One that breaks a limit of section 2, or has two values that differ only in capitals, is a failing test. `OneOf` is compared without capitals and gives our own spelling.
  - `Use { input, cached, written, output, cost }` means the same for all.
  - **OpenAI:** the cache is marked by hand after the rules, so that the articles are not written to it, for GPT-5.6 and later, by the version in the name. **Anthropic:** `cache_control` at the rules. **OpenRouter:** `data_collection: deny`, `require_parameters: true`, `max_price` with `request`; `reasoning` only when the model's `supported_parameters` has it, or no provider is left. `max_price` counts dollars for a million tokens, the list dollars for one, both as text. `max_price` is **twice the price of the list**, because the list has the price of one provider: for GPT-6 Luna on 2026-12-29 that of the slow tier, half of what the others take. The longest answer is `max_tokens` when the model's list has it, because more providers know that one, otherwise `max_completion_tokens`; with neither the model is not offered. The list is asked only for models that take a schema; it can still have several hundred KB or more, so Task 3 must not limit it to the 1 MB of an answer without looking. **Own address:** the schema also stands in the rules, and nothing about thinking is sent.
  - **Thinking:** Anthropic and OpenRouter say in their lists what a model takes. OpenAI does not, so the app knows six models from the documents. To any other model of OpenAI nothing is said about thinking, because it could refuse that, and it needs room for thinking in Task 5.
  - **What can be chosen is always the provider's own list.** What the app knows by name is only extra knowledge and hides no other model. Left out is only what cannot work: a model that the list calls retired, or that takes no schema or no chat by its list. `Model` also has the longest input and answer, when the list says them.
  - **In doubt the dearer number.** `Format::highest` gives the most that a request can cost, from the prices of the list: at OpenRouter twice as much, at Anthropic 1.1 times. An answer costs that much too when it does not say what applied. An answer of another tier or speed, or one that wrote to the cache for an hour or leaves out how much it wrote, has no cost of ours, and what was reserved counts.
  - Prices of `gpt-6-luna` and `claude-haiku-5-5`, with their date, in billionths of a dollar.
  - Recorded answers in `core/tests/it/ai/`, made from the documents and marked so, until Task 9 has real ones. Tests: `reads_the_answers_of_all_three`, `the_cache_is_counted_once`, `a_topic_with_other_capitals_is_ours`, `an_error_inside_a_success_is_an_error`, `each_sign_of_no_money_is_known`, `an_in_flight_402_is_a_short_wait`, `the_topics_keep_every_written_limit`.

- [x] **Task 3: The fetcher with a key.** `core/src/fetch/key.rs`; the rule for addresses moves from `server.rs` to `address.rs`. `KeyFetcher::new(address, reach, secret)` with `Reach { Public, Home, ThisComputer }`, and `ask(path, headers, body, limits)`. `ThisComputer` is loopback only, also with `https`. The body of an error is read up to 64 KB. `retry-after` and `x-ratelimit-reset` are read. `x-should-retry` is not given yet: Task 5 adds it to `KeyAnswer::Error`. The tests of `server.rs` stay unchanged. Tests: `several_requests_run_at_once`, `the_body_of_an_error_is_read_and_limited`, `http_is_refused_for_a_public_address`, `this_computer_is_only_loopback`.
  - The secret is an `Option`, because an own server can do without. The limits, bytes and time, belong to each request: a list of models can be larger than an answer. A path can have a query of plain names, for those lists.
  - **For the ledger:** `NotSent` and `OutsideAddress` mean surely not sent. `KeyAnswer::Error`, only 4xx and 5xx, and `Moved` mean sent and refused; the format decides which statuses, such as 408 and 5xx, are still unknown. `KeyAnswer::Success` is only 2xx. `Unknown` counts as paid: no whole answer, a 303, which can name the result of finished work, and every other status. A connection has 15 seconds, so that a server that is off counts as not sent.
  - Each question has a connection of its own, for the sync too: a kept one can have died in sleep, and the clock of the client does not notice.

- [x] **Task 4: The ledger.** `core/src/store/ai.rs` and the migration `ai`: `ai_connection` (provider, address, way of paying, reach, state, how often it was connected, pause with its reason, pauses in a row, limit in tokens, when its models were read), `ai_model` (the last list of a connection), `ai_choice` (job, connection, model or "Auto", automatic, state), `ai_usage` (the day in which it counts, time, the day where the user was then, connection, job, model, feed, tokens as `input`, `cached`, `written` and `output`, cost), `ai_day` (for each day and connection the sum of the rows that were deleted), `ai_budget` (one row: dollars, 5 at first; whether the ChatGPT plan may work in the background). `subscription.ai_allowed`, 0 at first.
  - **One row for each provider, address and way of paying.** It stays after disconnecting, as "disconnected", with its use and limit.
  - **The number of the migration** is 017 until it is merged, because 017 and 018 of the sync are not ready. It changes with the name of the file and its line in `MIGRATIONS`. Its fingerprint joins the others with the last pull request of 4 to 6.
  - **"Auto"** is an empty `model` (null) in `ai_choice`, because a provider can have a model called "auto". What it picked stands in `ai_usage.model`, as for every request.
  - **The last list of models is stored** for each connection, as we checked it and with its time: at most 1,000 models with names of at most 200 characters. What is known of each (`Model` of Task 2: prices, thinking, longest input and answer) is stored as JSON; a model that cannot be read is left out until the next list comes. After a restart without a network a request needs it, and Auto something to pick from. A new list replaces the old one whole, in one transaction; one that could not be read is not given to the ledger and replaces nothing. A chosen model that left the list is no longer offered, but `ai_model` still knows its last facts until the user chooses another. Disconnecting deletes the list, not the use and the limit.
  - **A switch that is damaged is off:** automatic work, the plan in the background and the permission of a feed count only when exactly 1 is stored.
  - **In doubt the dearer number.** A limit in tokens holds for every request of its connection, also for one with a price. An amount that cannot be right fills the limit, and so does a budget that cannot be read. A reservation that is dropped, or lost with the app, stays counted.
  - A feed can be allowed only while it needs that, see below. Otherwise it could become private later and be allowed unnoticed. Making it private, or taking that back, always forgets it.
  - The day is that of the user and comes from `desktop`, as for Home. `reserve` looks at the limit and writes in one transaction, together with `Results::begin`.
  - **A wrong clock:** `reserve` first gives each row whose own day has come, or whose `time` is not in the future, the day of its `time` again. That day is stored beside it, because core knows no time zones. Then it moves rows with a later day to today, and changes only `day`. So use from a clock that was ahead counts once more and then ages, and after one that was behind everything counts as before. In the month of its own day use always counts, also before that day: otherwise a clock with two different mistakes would free that month. A pause of more than a day is ignored, as in `pipeline::has_come`.
  - Use is kept for this month and the one before. Older rows go only when an answer has come, never at the start of the app. **Their sum stays** in `ai_day`, for each connection and the day on which it was sent, wherever a wrong clock had moved it, and both limits count it. So a clock that is ahead, however often, makes nobody forget what the real month has cost. Settings shows it without a job. The feed in a row goes after two days, also at the start.
  - **What can be paid at most with wrong clocks:** one limit for each month that the clock ever shows, and never more for it, however often the clock changes. With a clock that is right, that is one limit in a month. A provider only answers while its certificate is valid for the clock of this computer. If that is 60 days in both directions, the clock can show 5 different months within one real month, and 6 in a few, such as December. So at most 6 limits can be paid in it: 30 dollars with a limit of 5. What was spent early is missing in the later month.
  - **Nobody is locked out for long by a wrong clock:** its use fills at most the month in which the clock is corrected and the month that it had shown. For the ChatGPT plan these are single days: the one of the correction, the one that the clock had shown and, when that is in the next month, the first of that month. The user can raise the limit at any time.
  - **What comes late:** an answer whose row was already added up changes nothing, and the most that was reserved stays counted. That needs a clock that jumps by a month during a request. It is usually too much, and too little by at most 4 times what was reserved, or by a long answer of the ChatGPT plan.
  - **An answer counts only as far as it can be true:** for at most 5 times what was reserved, or one cent if that is more; only its own tokens can be more, see below. More cannot have been paid: the highest prices are reserved already, and the dearest step of a provider for long texts is 5 times the usual one. So one absurd number does not fill the month. Without a known price nothing is reserved in dollars; then the bound is 1,000 dollars for a million of the tokens that the answer used (these also at most 5 times those reserved), or one dollar if that is more. One dollar alone would be too little: a dear model that thinks for some thousand tokens can cost more. The tokens of an answer count up to 200,000, or up to the longest answer of the model, because the ChatGPT plan and some own servers take no limit. A model that has prices but no cost, because they are absurd or the text is too long, is refused, also with a limit in tokens (`NoRoom::NoCost`).
  - **Late news:** each connecting counts up `session`. A state, a pause, a list of models and the state of a job come with the `AiSession` of their beginning, and change nothing when it is over. Only connecting ends "disconnected". Settling needs no session, because the money was spent.
  - **Disconnecting turns off** automatic work of that connection and, for the ChatGPT plan, its use in the background. Connecting does the same, also over a connection that was not ended: another account could pay now.
  - **Results:** `find_ai_result` asks a feature what it knows. `give_back_ai` can make a question final in the same transaction, and `end_ai_question` does it without a request or later. A refusal by policy is settled as `DoesNotFit`, which counts and can be asked again, and ended later.
  - **Who needs the permission:** a feed at home, one that the user marked as private, and one that `may_be_private` (`ai_permission`). That function sees more than `looks_private`, such as a UUID, `pass=`, `code=` or random letters. It is one of its own, because `looks_private` also decides what is exported and shown, and that must not change for feeds that are there. No feed of the catalogue needs it. Of 230 usual public addresses 12 do; 9 of them look private in the whole app already, and the others are podcasts with a UUID (Acast, RedCircle, Omny). Of random tokens with 12 characters about 5 in 100 are missed, of longer ones fewer, except those of small letters only (6 in 100 with 16). An address that holds only a mailbox or only digits, such as that of Google Alerts, is not noticed.
  - **"Not private" is no permission (owner to confirm).** That mark is about the export and what the app shows, and may be older than the AI. When the address could be private, `ai_allowed` is needed all the same.
  - **The text comes only with the permission:** `Store::text_for_ai(article, reach)` reads both in one transaction and answers `NotAllowed` without it. An AI on this computer needs none. `TextForAi::is_private` says whether only the hosts of its addresses may stay. `reserve_ai` takes these texts (`Request::texts`), wants at least one for every job but the test, and asks for the permission once more: `NoRoom::Private` when it is gone, or when the text was read as a public one and is private now.
  - `ai_allowed` goes back to 0 when a feed is made private, removed or replaced. When two addresses are merged it stays only if both had it.
  - Tests: `a_month_begins_where_the_user_is`, `a_reservation_survives_a_restart`, `a_clock_that_was_ahead_costs_one_period`, `a_clock_that_was_behind_forgets_nothing`, `a_pause_from_a_wrong_clock_ends`, `the_feed_is_forgotten_at_the_start_too`, `followed_again_is_not_allowed`, `a_replacement_is_not_allowed`, `a_merge_keeps_the_stricter_one`, `nothing_of_the_ai_is_exported`. After the review: `a_clock_that_is_ahead_spends_the_month_only_once_more`, `late_news_changes_nothing`, `after_disconnecting_nothing_works_by_itself`, `what_is_given_back_can_be_final`, `an_absurd_answer_counts_a_few_times_what_was_reserved`, `a_price_without_a_cost_is_refused`, `the_number_of_a_request_is_never_used_again`, `a_feed_that_could_be_private_needs_the_user`, `a_clock_with_two_mistakes_frees_no_month`, `a_wrong_clock_locks_nobody_out_for_long`, `an_absurd_cost_without_a_price_does_not_fill_the_month`, `a_long_answer_counts_whole`, `a_text_comes_only_with_the_permission`, `the_permission_is_asked_again_before_sending`, `a_page_loaded_for_a_private_feed_is_private`, and those of `tests/it/private.rs`.

- [x] **Task 5: The gate.** `core/src/ai/{gate,job}.rs`: the seven steps of section 6 of the design, in that order, against a made-up provider. A job that waited for an equal one looks the result up again.
  - **Most cost:** one token for each byte of the whole request, and 1,000 on top because providers add words of their own, at 1.25 times the input price or at the price for writing to the cache, whichever is larger; then the answer; then the fee for a request. All prices are those of `Format::highest`, and that is also what OpenRouter gets as `max_price`. A request has at most 90,000 bytes, which keeps it below the higher price of section 2, and an answer at most 4,000 tokens.
  - **Room for thinking:** 25,000 tokens more, reserved too, where thinking cannot be turned off or nobody knows, and for own addresses. Never more than the longest answer of the model. A request that is too long for the model, with its answer, is not sent and is final for the article. For the ChatGPT plan 10,000 tokens for answer and thinking **[trial]**.
  - **The facts of a model at the start of a request hold until its end.** The gate reads them once with `Store::ai_model` and computes from them what it reserves and what it settles, also when a new list with other prices comes meanwhile. After a crash the reserved amount stands in the row, so no price is needed.
  - **Counted by us:** a token for each 4 bytes, both ways. For an own server the larger number holds.
  - **A field that the model refuses** (`Fault::FieldRefused`, from the code `unsupported_parameter` or `unsupported_value` with status 400, before any work): given back, and at once once more with `Model::bare`, which leaves out the thinking and the marks of the cache. It is a request of its own: from step 1, reserved anew, now with room for thinking. It does not count for `max_paid`. Until the app ends, the gate keeps the bare model. If a bare one is refused too, that is "any other 4xx". `service_tier` always stays, or a project could take a dearer tier.
  - **What an answer means:**

    | Came back | Money | The article |
    |---|---|---|
    | Complete, but does not fit, also `schema_enforcement_failed` | counts | Asked once more, then final |
    | Cut or refused by the AI, also `max_tokens_exceeded`, `refusal` or `content_policy_violation` of OpenRouter | counts; without a reported use the reservation stays | Final at once: it would happen again |
    | Refused by a policy (`RefusedByPolicy`): every code of OpenAI that ends with `_policy` or `_policy_violation`, except with a 401 | counts; without a reported use the reservation stays | Asked once more when another article got through after it, then final: see below |
    | 5xx, 408, `failed` or `error` inside an answer, 303, a status that is neither success nor error, a success that is too large or cut, time ran out, the app ended | the reservation stays | Unknown: see below |
    | No connection, a redirect other than 303, 401, 429, no money, model gone | given back | Not counted, asked again later |
    | Known refusal of the account or region: 403 for a country at OpenAI, 400 for `service_tier` because the project forbids the usual one, `permission_error` and `organization_on_hold` at Anthropic, `subscription_sharing_user_not_eligible`, `subscription_sharing_invalid_user`, `chatpass_v2_scope_not_authorized`, `chatpass_v2_invalid_authorization_context` | given back | Not counted. The connection waits for the user |
    | This one request is too large (`Fault::TooLarge`): 413, `context_length_exceeded` | given back | Final. It is the fault of the article: the connection does not wait |
    | Too dear for the account at once (`Fault::TooDear`): `weight_exceeds_budget` of OpenRouter | given back | Never final, not counted: see below |
    | Any other 4xx | given back | Final, and nothing else stops |

  - **Unknown:** when `max_paid` is reached and one of the tries was unknown, the article is asked once more after a day, and then no more. A `last` in the future counts as passed. **The largest price of that** is 3 requests instead of 2, each of the largest size: with `gpt-6-luna` or Haiku 5.5 4.1 cents for an article instead of 2.7. With a model for 2 and 10 dollars that always thinks it is about 1.55 dollars instead of 1.04. The limit of the month holds in any case.
  - **A 429 can also mean that one request is too large,** and OpenAI has no sign for it. So an article that got a 429 goes behind the others. When it gets a third one, it is too large and final only if it has more than 8,000 tokens, and other articles got through in between and all of those were smaller. Otherwise the provider is just busy, and it stays behind the others. A 429 with `x-should-retry: false` of OpenRouter is so at once. `Format::error` gets this header then and says `TooLarge`, so the gate knows no provider.
  - **Too dear for the account:** OpenRouter allows a part of the balance at once, so with nearly no money every article gets this. The article goes behind the others and is asked again at most once a day. When nothing else gets through either, it is "no money", and the connection waits as for that.
  - **Refusals by policy** can also mean that OpenAI took the access away for the whole account, with the same code. So such an article waits, in memory, until another one got through after it. Then it is asked once more, and after a second refusal the next one that gets through makes it final. Three in a row pause the job until "Try again", and none of the three is final. What waited when the app ended is asked again, within `max_paid`.
  - What is final counts, in memory, for the 20 in a row that pause the job until "Try again". The pause is the `state` of `ai_choice`.
  - **Waits of a connection:** 1 minute after a failure, then twice as long, at most a day; the ChatGPT plan begins with an hour. "No money" waits until the time that the provider names, at most a day, then one request tries. "Try again" ends each wait at once. A refused key waits for the user.
  - **Lost answers in an outage** keep their reservations, so they must be few. After the first one only one request at a time goes out. After 3 in a row the connection waits an hour, then twice as long, at most a day, with one request each time. When those in a row have reserved more than a tenth of the limit of the month together, and are at least 3, it waits for the user instead. So an outage costs 3 requests or a tenth of the month, whichever is more, and what was already on its way at its beginning: with `gpt-6-luna` it goes on by itself for weeks, and with the dearest model of the table above it stops after 3, about 1.55 dollars. An answer of any kind begins the count again. `failures` of the connection survives a restart. Test: `an_outage_does_not_use_up_the_month`.
  - **Before sending,** after reserving, the gate checks once more that the session of the connection is the one whose key it has. Otherwise it gives the money back.
  - **`Permit`** is good for one request and at most the amount that was shown. Such a request is not repeated by itself.
  - Tests: one for each row above, `not_eligible_costs_no_article`, `a_408_keeps_its_reservation`, `a_last_try_in_the_future_has_passed`, `two_equal_jobs_pay_once`, `after_waiting_for_a_place_it_is_checked_again`, `an_unknown_one_is_asked_once_more_after_a_day`, `money_comes_back_with_the_month`, `twenty_in_a_row_from_five_feeds_pause_the_job`, `a_permit_works_once`, `an_article_that_is_too_large_holds_up_nobody`, `a_busy_provider_makes_no_article_final`, `an_almost_empty_account_loses_no_article`, `three_refusals_by_policy_pause_the_job_and_lose_nothing`, `a_refused_field_is_left_out_once`, `what_is_reserved_is_the_max_price`.

  - **Built, and what differs:**
    - **The compiler holds the door.** `KeyFetcher::ask` takes only a `Question`, and only `ai/gate.rs` can make one, from a `Reservation`. The fetcher got `list` for the lists of models of Task 6: a `GET` without a body, whose path is a word of the app. The function that sends any text is private to it.
    - **Whose permission counts.** The gate gets its texts only from `Store::text_for_ai`. Of a story that several feeds have, the feed whose text would be sent decides, also for a page that was loaded for it: nothing of the others is in that text. Were a text ever from several feeds, the strictest would have to decide. A job about several articles needs the permission for each of them. The text of a feed that needs a permission keeps only the hosts of its links, for every AI, also when it was given.
    - **It is reserved after waiting for a place,** not before. So a job that waits costs nothing, and dropping it is free. After the waiting all is looked at again from step 1. The permission for the texts is asked once more in the transaction that reserves, and after it the switches, the session and the key in memory.
    - **`Clock`** is given to the gate, because core knows no time zones: the time, the day of the user, and when a day begins there. `Wait` for the next month or day needs that.
    - **Sleep:** the timers of the client stand still while the computer sleeps. The gate looks at the clock every tenth of the time limit and ends a request that is older than 1.2 times the limit. It counts as unknown. A clock that is put ahead during a request does the same.
    - **"Auto"** is `NeedsUser(Auto)`, also for a job that the user starts, until the plan for labels says how it picks.
    - **"Waits for the user" after an outage** is the state `Paused` of the job, as after 20 in a row, because the connection has no such state and the tables stay. Another job of the connection only waits its hour. With a limit in tokens, a tenth of that counts too.
    - **After a restart** at most 2 lost answers in a row are remembered, from `failures`. So the first one that is lost again counts as the third.
    - **Behind the others:** the gate has no queue, so such an article waits twice as long as its connection, in memory. It is not asked before, whoever asks.
    - **What the user starts** does not wait for a pause, nor behind the others, as in section 8 of the design: it is tried at once, and a success ends the pause. It waits only for the day after a lost answer, as automatic work does.
    - **"When nothing else gets through either"** is 3 different articles that were too dear, without a success in between.
    - **Three refusals by policy** pause the job only when they are of at least 2 feeds. Otherwise one hostile feed could stop it. Those of one feed wait until another article gets through, and are then asked once more.
    - **Too long for the model** is judged with a token for each 4 bytes, because with one for each byte articles would be lost that fit. In doubt the provider refuses it, which costs nothing. The answer is added only for OpenRouter, whose lists count both. More than 90,000 bytes is always too long.
    - An article without words is `NoWords` and not stored as final, because its text can still come. `LeftOut` is for ever.
    - A second try after an answer that does not fit is done at once, by the same job. After a `Permit` it is not.
    - The ChatGPT plan can be used only with the stream of Task 7. Its rules about waiting and reserving are here already.
    - The tests of the gate use a made-up provider at a real address of this computer. Its book of what was really paid is compared with the ledger after each step, with answers that are slow, cut, doubled or wrong about their use, dropped requests, restarts and several wrong clocks in a row. What was paid never exceeds one limit for each month that the clock ever showed.
  - **After the review.** Where it says something else above, this holds:
    - **A refusal by a policy belongs to one connection and its session.** Only that connection looks at it, and connecting again forgets it, as all that the gate remembers of a connection except who has a place. Late news of an earlier session changes nothing in memory. At most 1,000 refusals of a job are remembered. When another article gets through, a refused one is asked **once more**, because it could have been the account. When it is refused again, the next one that gets through makes it final. `max_paid` holds in any case. So a flagged article is mostly paid twice instead of once.
    - **What the user starts,** also the test of a connection, passes a refusal by a policy. When it was paid `max_paid` times already it is `Failed(Policy)`, and not final.
    - **The key of a question** also has the largest number of a list, the longest text and `max_answer`. So another limit is another question.
    - **A 401 counts only for the key that was sent.** When the gate has another one by now, also of the same session, the request is given back and asked again from step 1. Task 7 can renew between the answer and its closing, where the gate can wait: after `set_key` the same path asks once more. That it renews only once is up to Task 7. `set_key` does not end `KeyRefused`: whoever gives a new key sets `Connected` afterwards.
    - **A `Permit`** counts only for what the user starts. With automatic work it is ignored. It holds until something can have been paid: after a refused field, or a 401 with a renewed key, the gate asks again with the same one, because that surely cost nothing. So the user is never asked twice for one request.
    - **Three refusals by a policy pause a job** only when each is the first one of its article. Between two of the same article another one got through, so the second says nothing about the account.
    - **For the first feature: one sleeper for each job,** not one for each article. While somebody lacks room, each settled request wakes all who sleep.
    - **The `Results` of a test of a connection remember nothing:** `find` always says `Open` with nothing paid (`NotKept`). Otherwise two refusals by a policy would block the test for good.
    - **Who sleeps until `Wait.until`** hears through `Gate::ended_waits` that a wait ended early: after "Try again", a new key, a success that ended a pause or lets refused articles be asked once more, and when reserved money came back after somebody had heard that the limit is reached. The daily share of a feed is not among them, or each answer would wake everybody all day. It does not say which one, so whoever hears it asks again. What the user changes in the ledger tells it too, see Task 6.
    - **Places are given in order, the user first.** After 3 of the user in a row the background has its turn, so nobody waits for ever. A job takes first its place and then the turn for its question. Otherwise the user would wait behind the background for the same article. The price: two equal jobs at once hold two places for one request.
    - **Failures of what the user starts** change nothing for the background: no pause, no count of lost answers, and the article does not go behind the others. A success of the user still ends a pause.
    - **"Too large" after a 429** only above 8,000 tokens, with 4 bytes for each. A label has 3,000 to 4,500, and the largest request of the gate about 22,500. The limits for a minute that providers write down are far above both: at least 500,000 tokens at Anthropic on its first tier, and at least as many at OpenAI for the cheapest model (its pages do not agree), read on 2026-12-29. Lower ones can only be those of new accounts, free models and users who set one. So a small article is never lost because a provider is busy.
    - **Addresses in a private text:** a login with a password counts also without a slash after it (`ana:pw@host`). A number is no host when only another number follows it, as in "3.5/10": without spaces the rest of the sentence would go too. With a port, a path or a query it is one ("nas.2/x"), and so is an IPv4 address, whatever is stuck to its beginning. **In every text** an address that is percent-encoded counts as one, up to four times encoded; in a public one only with its scheme. In doubt more goes.
    - **"Try again"** is one statement of the ledger for all jobs of the connection (`Store::end_ai_pauses`), so there is no list of kinds that could miss one.
    - After an outage articles can still become final though the provider never worked on them, as the rule for unknown answers says.
    - Tests: `refusals_are_forgotten_with_their_session`, `a_refusal_belongs_to_its_connection`, `a_late_refusal_says_nothing_about_a_new_session`, `what_the_user_starts_passes_a_refusal_by_policy`, `a_late_401_does_not_stop_a_renewed_key`, `a_permit_is_only_for_what_the_user_starts`, `who_sleeps_hears_that_a_wait_ended_early`, `money_that_comes_back_at_the_last_moment_is_not_missed`, `places_are_given_in_order`, `the_user_goes_first_and_the_background_gets_its_turn`, `the_user_does_not_wait_behind_the_same_question`, `tries_of_the_user_do_not_lengthen_the_wait_of_the_background`, `a_small_article_is_never_too_large`, `try_again_reaches_every_job_of_its_connection`, `flagged_articles_that_are_asked_once_more_do_not_pause_the_job`, `a_permit_holds_until_something_can_be_paid`, `whoever_leaves_the_line_calls_the_next_one`, `who_sleeps_hears_that_a_key_came`, `a_home_address_with_something_stuck_to_it_keeps_no_token`, and one for each of the nine deliberate breaks that no test had noticed.

- [x] **Task 6: Connections with a key.** `core/src/ai/connect.rs`, `desktop/src/ai.rs`. Commands: `aiStatus`, `connectAi`, `disconnectAi`, `aiModels`, `testAi`, `retryAi`, `chooseAiModel`, `setAiAutomatic`, `setAiLimit`, `setFeedAi`. The key goes in and never comes out, and an address with a login is refused. After a 404 for the list below an own address, the same with `/v1` is suggested. An own address on the internet, and a model of a known provider without a price, need a limit in tokens first.
  - **The list of models** is asked anew when the user opens the choice, and at most once a day for a model that is gone. A list that cannot be read keeps the last choice. No model waits for an update of the app: one without a known price works with a limit in tokens.
  - **Choosing a model sends the test request,** which passes the gate and never has an article. It shows a model that cannot answer, such as one of OpenAI that is not for text, because that list does not say it. Such a model is not chosen, and the last choice stays.
  - **These ask:** connecting; automatic work; another connection or model for an automatic job, with the names of the private feeds that go along; a private feed; a higher limit; a request above it. It names at most 5 feeds, then "and 12 others".
  - **A list that could not be read,** or is no list, changes nothing. A chosen model that is missing in a good list stops its jobs with a reason, and its facts stay for what is still on its way.
  - The last pull request of 4 to 6 adds the fingerprint of the migration and removes its exception in `a_released_migration_never_changes`.
  - Tests: `another_address_erases_the_key`, `a_key_that_was_not_stored_makes_no_connection`, `a_model_without_a_price_needs_a_limit`, `disconnecting_stops_what_waits`, `the_test_sends_no_article`, `a_model_that_is_gone_stops_its_jobs`, `status_has_no_secret`.

  - **Built, and what differs:**
    - **Nobody can forget the signal.** `Store::change_ai` is the one way for all that the user changes: one transaction, and then the signal that a wait ended. It lives in the store, and `Gate::end_waits` is private. So also what lowers a limit wakes those who sleep. They ask again, which costs nothing.
    - **A yes counts only for what was shown.** `choose_ai` gets the choice that the question was about, and `choose_ai` and `start_ai_automatic` the session. When one of them changed meanwhile, nothing changes and the command gives false. `set_ai_limit` raises a limit only when it is told that the user agreed.
    - **The key and the ledger.** The column `ai_connection.has_key` says that the Keychain may hold a key. It is set before the key is stored and cleared after it is deleted. So an app that ends between any two steps leaves nothing that the next start does not find. A key that was stored for a connection that never began is not used: it waits as `NoKey`, and automatic work is off, because it could be another account.
    - **Shared with the sync:** who came last (`newest.rs`), the rule for addresses (`fetch/address.rs`), the type of a secret in a command (`Entered`), the rest after a refusal of the Keychain, and deleting what is left.
    - **Another address is another connection.** `connectAi` takes the ID of the one that it replaces, and deletes the key of that one.
    - **A list that is not empty but has no readable model** is unreadable. A list cut at 1,000 models says nothing about one that is missing. A model that is back in the list makes its jobs ready again.
    - **After a restart** no key is read until somebody needs it. A feature has to call `Connections::open` before automatic work.
    - **"Auto"** can be stored, without a test. Turning on automatic work is refused with `auto`, until the plan for labels.
    - **Choosing for an automatic job** first tests the model, and then asks.
    - **Only local builds** offer it, as section 1 says: the stable and the dev app refuse each command with `not_allowed`. The sync refuses only in the stable app.
    - **The UI cannot flood the user:** one question at a time, 5 seconds of rest after a no, and nothing is asked that cannot work or changes nothing. Names of others are cleaned, cut at 60 characters, and stand in quotes on a line of their own.
    - **Played through on paper** with this migration: both sign-ins (their two entries in the Keychain need one mark), the screen, and labels with "Auto" for each type of task. Nothing is missing. Labels keep their results in a table of their own. The limit in tokens counts by day for the ChatGPT plan, so Task 7 has to say so in its question.

- [ ] **Task 7: The two sign-ins.** `core/src/ai/sign_in/{mod,chatgpt,openrouter}.rs`, `core/src/ai/tokens.rs` for renewing, `desktop/src/sign_in.rs` for listener and browser. Commands: `signInAi`, `cancelAiSignIn`, `setAiInBackground`, which asks.
  - **The stream,** only for the ChatGPT plan: `KeyFetcher::ask_in_parts`, which gives each part to a function that can stop it, and `ai/format/stream.rs`.
  - **ChatGPT:** `127.0.0.1` and the path `/auth/callback`; all addresses of OpenAI are fixed in the code. Signature with `aws-lc-rs`, RS256 only. The second Keychain entry has client ID, installation (`urn:uuid:` and a UUIDv4) and `sub`.
  - **Another account:** client ID, `sub` and tokens are replaced only after the new sign-in was checked; then the old session is ended. The installation stays.
  - Tokens are renewed 5 minutes before their end, but not before `earliest_refresh_at`, and once after a 401. These end the sign-in: `invalid_grant`, `invalid_refresh_token`, `token_expired`, `refresh_token_expired`, `refresh_token_invalidated`, `refresh_token_reused`.
  - **OpenRouter:** `localhost`, so the listener takes the same port on `127.0.0.1` and `::1`, or another program could answer on the other one; `state` and `key_label=feedstone`, no `limit`.
  - **Built from the documents, without the trial.** Until somebody with an account has tried it, only local builds offer the ChatGPT way, also when the other ways are shown elsewhere. If the plan takes no schema, the rules ask for JSON, and the check of the gate decides **[trial]**.
  - Tests: `a_failed_change_of_account_keeps_the_old_one`, `each_of_these_codes_ends_the_sign_in`, `cancel_frees_the_port`, `both_loopback_addresses_are_ours`, `a_second_sign_in_ends_the_first`, `a_stream_without_its_end_is_no_answer`, `a_stream_cut_at_every_byte`, `stopping_closes_the_connection`.

- [ ] **Task 8: Settings.** `ui/src/settings/Ai.tsx` with its parts, and the switch in the menu of a feed that needs the permission. The question before automatic work names how many feeds count as private and stay out, and shows them, with the switch for each: also those that only could be private (`ai_permission`). Connections with their state and "Try again"; model for each job; limits; use of this month and today; what waits and why. After the first ChatGPT sign-in once "You're using your ChatGPT plan", with "Got it", because OpenAI asks for it. The model is chosen for each type of task, with "Auto" first; while no job exists, this is not shown. **Auto** stays inside the connection that the user chose, so it never changes who reads the articles or who is paid. How it picks comes with the plan of the first feature, for the owner to approve, and must work with models that came after the app. Tests: `only_local_builds_have_it`, `the_key_field_is_emptied`, `cancel_is_always_there`, `each_reason_has_words_and_a_way_out`, keyboard only, the largest letters.

- [ ] **Task 9: The whole.** With a made-up provider, a month of 1,000 articles a day, with failures, restarts and a changed clock. No limit is passed, except as Task 4 says for the clock, and no article is paid more often than Task 5 allows. Then by hand, by the owner: each sign-in and one request for each connection, one of them with all topics at Anthropic. Their answers replace the made-up ones, without IDs, and correct the numbers of Task 5. Also to try: a model of OpenRouter whose list has `structured_outputs` but not `response_format`, which perhaps no provider takes with `require_parameters`; and a field that a model of OpenAI does not know, whose code could be `unknown_parameter`, which is no sign for a second try yet. Update design, glossary, decisions and roadmap.

**Review focus:** in Task 5 `sleep_ends_a_request_and_keeps_its_reservation` and `a_request_counts_in_the_month_of_its_start`; in 6 `a_refused_keychain_waits_for_the_user`, `a_local_server_that_is_off_is_asked_later` and `a_replaced_key_stops_requests_with_the_old_one`; in 7 `sleep_does_not_lengthen_a_sign_in`.

## 7. Questions for the owner

The owner answered yes to both on 2026-12-29.

"Yes" accepts the recommendation with its price.

**1. Do you approve these differences from the design?** *Recommended: yes, all.*

| The design | This plan, and why | What you lose |
|---|---|---|
| Reserves the full input price | 1.25 times that, because writing to the cache costs so much | A little less fits under the limit at the same time |
| Sends the rules to ChatGPT in `instructions` | At the beginning of the conversation, or the newest models never cache them | Nothing |
| "Too many requests" means wait | It can also mean that your money there is used up. Settings says so, and the app tries once a day | New money can be noticed a day late, unless you press "Try again" |
| An answer that does not fit is asked for once more | Not when it was cut or refused: that would happen again. After an outage once more, a day later | Some articles stay without a result. After outages one can be paid three times: at most about 4 cents with the cheap models, about 1.55 dollars with a model for 2 and 10 dollars that always thinks. The monthly limit holds |
| Use has no feed | The feed stands there for two days, or nobody could count its daily share | For two days the database knows which feed paid for a request |
| Three tables, with the failures in a row | A fourth one for the limit of all keys together. Failures are counted in memory | After a restart the 20 failures are counted anew |
| Does not say what stays after disconnecting | Provider, address, limit and use stay, or connecting again would give a new limit | The address of a server that you no longer use stays on your Mac |
| Refuses another ChatGPT account | You can change it, after a question | Whoever can use your Mac can do that too. Going back to the first account registers feedstone there a second time |
| Asks OpenRouter for a key with a spending limit | Without one: it is for the whole life of the key, so all would stop after some months. Ours holds | A thief of that key is stopped only by a limit that you set at OpenRouter |

**2. Shall web addresses in a text be shortened before it is sent?** A token can stand in it. *Recommended: yes.* In private feeds and feeds at home only the host stays. In all others the path stays too, without login, query and fragment. The price: in a private text the AI sees `github.com` and not which project, and in a public one not which video. **A code that stands alone in a text is not found.** `docs/security.md` gets this:

> Web addresses in a text are shortened before it is sent. For private feeds and feeds at home only the host stays; for all others the path stays too, without login, query and fragment. A secret in the name of a host, or a code that stands alone in the text, is not found and is sent. So is a secret in the path of an address, when the feed is not marked private.
