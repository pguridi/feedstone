# Phase 2a: Your Topics. Design and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** waits for the owner's approval, with the eight questions below. No code before that.

**To decide, read up to "Questions for the owner".** The rest is for whoever builds it.

**Goal:** You choose topics, and Priority picks the day's articles by them and says why. No key, no cost, and no text leaves the computer.

**Architecture:** A labeller in core gives each new article up to three topics: from the catalogue's knowledge of its feed and, once you downloaded it, from a small language model on your computer. A pure function in core ranks by those topics. Both are built so that the labels of your own AI (2b) take the place of the local ones without another change.

**Tech Stack:** as today. New in core, only from Task 5: `fastembed` 8 without its downloader, which brings `ort`, `tokenizers` and the C++ library ONNX Runtime.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 6 and 8 to 12, `docs/security.md`, `docs/taxonomy.md`, `docs/research/2026-12-27-phase-0-results.md`.

## The parts of phase 2

| Part | What you get | Needs |
|---|---|---|
| **2a, your topics** | Choose topics. Priority is made from them, with reasons. Free and local | nothing |
| **2b, your own AI labels** | A key or a local server, better topics and free tags, with a usage counter and a monthly cap | 2a |
| **2c, what you like** | Interests in your own words, important keywords, thumbs up and down, "similar to what you liked" | 2a |
| **2d, summaries and digest** | A summary on request, and the daily briefing | 2b |

**2a comes first** because it works for everybody, spends nothing and adds the smallest new attack surface. It also makes what the others need: the table of labels, the ranking, the reasons, and a set of articles that measures any labeller. With keys first, labels would arrive and nothing would use them.

**2b.** Settings gets "AI": Anthropic, OpenAI, OpenRouter, or an address of your own for Ollama and LM Studio. The key goes into the Keychain and is locked to its address. Labelling is off until you turn it on, and that question shows an estimate for *your* number of articles, what is sent, and to whom. One article for each call, only title and excerpt. The counter and the cap come in the same part, because no automatic call may exist without them. Private feeds and feeds at home are never sent to a provider. The test set of 2a says whether a model is better than the free labels.

**2c.** Your interest text is compared on your computer with the vectors that 2a stores. "Similar to what you liked" was weak in phase 0 (39 to 44% with two examples), so it is measured first and left out if it stays weak. Its thumbs are facts about you: they never go to a provider.

**2d.** Summaries on request, then for each feed if you turn it on. The digest is the only call with several articles, so one article could distort it. It gets the strictest checks: only IDs that we sent come back as links. It comes last, because it costs most for each call and needs good topics to group by.

## What you see

At first Priority works as today. Its empty text and Settings offer "Choose topics". The topics that you choose at the first run count too. Your followed feeds suggest topics, but nothing is chosen for you.

```
Settings > Topics                          Home
┌───────────────────────────────────┐      ┌──────────────────────────────────────┐
│ Your topics                       │      │ Priority   10 left                   │
│ From your feeds: [+ Linux] [+ AI] │      │ Async closures, one year later       │
│ ☑ Programming       all of it  ▾  │      │ Example Blog · 2 h · Rust            │
│ ☐ Science                      ▴  │      │ Cómo funciona la nueva sonda         │
│    ☑ Space   ☐ Physics   ...      │      │ Diario · 5 h · Space                 │
│ ───────────────────────────────── │      │ Notes from our own server            │
│ Recognise topics on this computer │      │ Ana · 1 h · Important feed           │
│ For feeds that feedstone does not │      │ Show more                            │
│ know. Articles stay here.         │      │ Everything else   newest first       │
│ [ Download, 252 MB ]              │      │ ...                                  │
└───────────────────────────────────┘      └──────────────────────────────────────┘
```

- A topic of the first level includes all below it.
- The reason is the topic that matched, in your language. The reader shows the topics of the article beside its tags.
- While it downloads: "84 of 252 MB" and "Cancel". Afterwards: a switch, and "Turning it off deletes the model".
- Without topics and important feeds, Home stays as it is today.

## Where the design and today's code differ

| The design says | Today | This plan |
|---|---|---|
| The model is on by default and downloaded once | Nothing would tell the user about 252 MB | One button that names the size. After that it is on (question 2) |
| Without a key, topics come from similarity to the definitions | The catalogue came later: 588 feeds with topics that somebody chose after reading them | The catalogue counts too, and works without a model (question 4) |
| 12 topics were tested in phase 0 | The list has 129, many close to each other | The phase 0 numbers do not carry over. Task 1 measures again before anything is built on it |
| In phase 1, keywords can be important | Not built, and neither are thumbs | Both in 2c |
| The daily set closes when the first refresh ends | New articles have no topics at that moment | Closing waits for the labeller, at most 60 seconds |
| Picks are never taken back | At the first open the set may fill up with what is there | Stays. Before the refresh, only articles with a matching label or an important feed enter |
| Topics that are chosen at the first run | Only their feeds are followed; the topics are forgotten | They are stored as your topics |
| A few topics have only one feed; look again before the first label is stored (`taxonomy.md`) | 16 topics have at most one feed. The 5 without any are first-level, and have feeds below them | Task 1 looks at them. Expected: keep all, because a topic can still be retired later |
| Private feeds are secrets in logs and exports | No rule about AI | 2a sends nothing. 2b never sends them, and adds that to `docs/security.md` |

## Facts

Looked up on 2026-12-29. "Not verified" says what is open.

**The model:** multilingual MiniLM, as decided.

| | |
|---|---|
| Licence, languages | Apache-2.0. 50 languages, among them English, Spanish and Portuguese ([model card](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2)) |
| Input, output | At most 128 tokens; 384 numbers |
| File of phase 0 | [Qdrant's copy](https://huggingface.co/Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q), revision `faf4aa42`: model 235.1 MB, SHA-256 `634d0f66…e659a99`; tokenizer 17.1 MB, `fa685fc1…46ded00`. Together **252 MB** |
| Smaller file | The makers' own 8-bit version, revision `e8f8c211`: model 118.4 MB, `783fea82…22d375a672`; tokenizer 9.1 MB. Together **128 MB**. Its quality here is not measured |
| Speed and memory, phase 0, M4 | 214 short texts a second, 0.4 s to load, 796 MB at the peak. So 1,000 articles a day are about 5 seconds of work |

**The code that runs it**

- `fastembed` 8.1.2 (Apache-2.0) can load a model from bytes and be built without its own downloader. It needs exactly `ort` 2.0.0-rc.15 (MIT or Apache-2.0), a release candidate. `tokenizers` is Apache-2.0, ONNX Runtime [MIT](https://github.com/microsoft/onnxruntime/blob/main/LICENSE).
- `ort` loads a finished ONNX Runtime from `cdn.pyke.io` **while building**, and checks it against a SHA-256 in the crate (read in the source of `ort-sys`). For Apple Silicon it is 9.7 MB packed. `cargo deny` does not see this file.
- There is none for Intel Macs. v1 is for Apple Silicon first; an Intel version would need its own build.
- `tract-onnx` 0.23 (MIT or Apache-2.0) runs such models in Rust alone. Whether it can run this one, and how fast, is not verified. Task 1 tries it.

**How the model reaches you.** Inside the app, every update would carry it again, and each push to `develop` makes one. So it is a separate download, only after a click, with length and SHA-256 fixed in the code. As a file of a release in our own repository, only GitHub learns of it, which the updates ask anyway. GitHub allows [files under 2 GiB, without a limit on traffic](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases).

**Providers, for 2b.** Prices in dollars for a million tokens.

| | Cheapest current model | Input / cached / output | Structured output | Your text |
|---|---|---|---|---|
| Anthropic | `claude-haiku-5-5` | [0.10 / 0.01 / 0.50](https://platform.claude.com/docs/en/about-claude/pricing) | [`output_config.format`](https://platform.claude.com/docs/en/build-with-claude/structured-outputs). Lengths and most counts are not enforced | [Not kept by default, not for training](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention) |
| OpenAI | `gpt-6-luna` | [0.10 / 0.01 / 0.50](https://developers.openai.com/api/docs/models/gpt-6-luna) | [`text.format`, strict](https://developers.openai.com/api/docs/guides/structured-outputs), up to 1,000 enum values | [Logs up to 30 days, not for training](https://developers.openai.com/api/docs/guides/your-data). `store: false` is needed |
| OpenRouter | many | [The provider's price, plus 5.5% when buying credit](https://openrouter.ai/docs/faq) | [`response_format`](https://openrouter.ai/docs/guides/features/structured-outputs), with `require_parameters` | Some providers may train on it, [unless `data_collection` is `deny`](https://openrouter.ai/docs/guides/routing/provider-selection). We always send that |
| Ollama, LM Studio | your own | 0 | `response_format` with a schema ([Ollama](https://github.com/ollama/ollama/blob/main/docs/capabilities/structured-outputs.mdx), [LM Studio](https://lmstudio.ai/docs/developer/openai-compat/structured-output)) | Stays where the server is |

Both cheap models think before they answer unless told not to, and that is billed as output: `thinking: disabled` and `effort: none`. OpenRouter puts the [cost into each answer](https://openrouter.ai/docs/guides/administration/usage-accounting).

**Not verified:** how large ONNX Runtime makes the app and which macOS it needs; whether GitHub serves a release file in parts; the licences of all crates that `fastembed` brings (`cargo deny` runs in Task 1); whether each provider takes our list of 129 topics as a schema; how small local models follow a schema; the quality of any provider's labels. Nothing was called with a key.

## With and without AI, and what it costs

| | Topics come from | Reasons |
|---|---|---|
| Nothing turned on | Important feeds, and the catalogue for the feeds it knows | yes |
| With the local model (2a) | also the article itself, for every feed | yes |
| With a key (2b) | your AI, which also adds free tags | the same, from our code |

**2a costs nothing.** For 2b, with 230 feeds and about 1,000 new entries a day (30,000 a month), one call each:

| Model | The shared part is cached | Nothing is cached |
|---|---|---|
| Haiku 5.5 or GPT-6 Luna | **$3 to 5 a month** | $10 to 16 |
| Sonnet 5.6, for comparison ($2 / 0.10 / 10) | $49 to 94, plus thinking, which cannot be turned off | $198 to 318 |
| Local | $0 | $0 |

An estimate, with no call made: 3,000 to 4,500 tokens of rules and topics, the same in every call; 100 to 300 for the article; 40 to 100 for the answer; the cache written at 96 refreshes a day. A story of several feeds is labelled once, so the true number should be lower.

## How it works

**Labels.** What is read is title and excerpt of the text that the card *shows*, cut to 1,000 characters and then 128 tokens. So a feed that joins a newspaper's story cannot change that story's topics. If the shown text changes, the article is labelled again. Only articles of the last 30 days are labelled, the newest first.

1. The vector of the text is compared with one vector for each topic. These ship with the app, made from the definitions, the names in three languages, and our own catalogue descriptions.
2. Each topic's score is measured against its usual score. That is the cure for the few topics that attracted everything in phase 0.
3. A topic that the catalogue gives the feed gets a bonus. This counts only when the feed's own text is shown (`Use::Own`) and its address has had no new owner.
4. A fixed curve turns the score into a confidence from 0 to 1. Up to three topics above the limit stay, without the one above a kept topic. None is a valid result.

Without the model, the labels are the catalogue's topics for the feed, with the confidence that Task 1 measures for them (0.5 until then). Publisher tags are a hint in the text for the model, and never set a topic, as decided.

**Ranking.** Candidates are articles of followed feeds, not done, not old, never picked before, seen in the last 3 days, with a chosen topic or an important feed. The weights are **[call]**:

```
score = 1.0 × confidence of the best chosen topic      (0 to 1; several topics never add up)
      + 0.6 if the feed is important
      + 0.3 × 0.5^(age in days)                        (age from the earlier of "published" and
                                                        "first seen", so a new date gains nothing)
      + up to 0.1 for Hacker News points               (0.1 at 500 or more, on a log scale)
```

A feed gets at most 3 of the 10 places, and so does a site. Only when nothing else is left do its others fill the rest, and then older articles of important feeds, as today. The same input gives the same picks; ties go to the newer article, then the ID. The reason is stored with the pick, so it stays true when you change your topics.

**The model's life.** It is loaded when articles wait, works in groups of 16 with two threads, and is dropped after 30 seconds without work. A marker file is written before it is loaded and removed after. If the app died twice in between, the model is turned off and Settings says so, because a fault in C++ would otherwise end the app at every start.

## Security

2a sends no text anywhere. The rows for 2b are here so that 2a prepares for them; the plan of 2b has the details.

| Attack | What holds | Hostile test |
|---|---|---|
| An article tells the labeller what to say | The local model only makes numbers. It follows no instructions, and all it can give is an ID from our list | `instructions_in_an_article_give_only_topics_of_the_list`, in three languages |
| Text in a reason | A reason has a code and topic IDs, never words of an article | `a_reason_holds_no_text_of_an_article` |
| A feed pushes itself up with words of many topics | Only the best topic counts, confidence ends at 1, 3 places for each feed and site | `a_feed_stuffed_with_topics_gets_three_places` |
| A feed uses dates in the future, or posts the same again and again | The earlier of the two dates counts; an article is picked once; places are counted by feed | `a_date_in_the_future_gains_nothing`, `a_thousand_new_ids_get_three_places` |
| A feed changes the topics of a newspaper's story, or calls itself a known feed | Only the shown text is read. The catalogue is matched by address, not by name | `a_feed_that_joins_a_story_leaves_its_topics`, `a_feed_with_a_known_name_gets_no_bonus` |
| A new owner of a known address | No bonus after `new_owner_at` | `a_new_owner_loses_the_bonus` |
| A text that is huge, or full of odd characters | Cut before the tokenizer; 10 seconds for a group, then those articles count as having no topics | `odd_texts_neither_stop_nor_panic`: 10 MB, zero-width signs, one endless word, damaged emoji |
| A changed model file | Https only, public addresses only, exact length and SHA-256 before the first use and at each load | `a_model_with_one_other_byte_is_never_loaded`, `a_longer_file_stops_at_its_length`, `a_redirect_home_is_refused` |
| A script in the UI starts downloads | The commands take no address. One download at a time, and 3 for each day | `the_fourth_download_of_a_day_is_refused` |
| *2b:* an article steers your AI | No tools, no other article, no facts about you in the call. The answer is read as data: unknown topics, more than 3, or tags over 40 characters are dropped, and links and signs that hide are removed | recorded answers: an unknown topic, 500 tags, HTML, no JSON, a refusal, one that was cut |
| *2b:* a key leaks | Keychain only, the UI can set and delete, bound to its address, redirects refused for calls with a key | a redirect with a key; a changed address; a key in each kind of error |
| *2b:* private text leaves | Private feeds and feeds at home are never sent, also not as part of a story | one story from a private and a public feed sends only the public text |
| *2b:* it spends too much | The most that a call can cost is reserved before it starts; at the cap automatic work stops | calls that run at the same time; a wrong clock; an answer without usage |

**What the world learns from 2a:** GitHub sees that somebody at this IP address downloads the model.

### Proposed text for `docs/security.md`

It goes in only after the owner approves it (question 8).

| Threat | Defence |
|---|---|
| An article or feed talks its way to the top | Our code ranks. Topics come from a fixed list, only from the text that is shown, and several never add up. A feed and a site get at most 3 of the 10 places of a day while others are left. The reason for a pick holds topic IDs, never words of an article |
| The local model | Downloaded only after a click, over https from one fixed address, and used only with the expected length and SHA-256. It gets text and returns numbers. The library that runs it is C++ in the app's own process: it reads only that file, and numbers that our Rust code made from at most 1,000 characters. After two crashes in a row it stays off |

> **Supply chain, added:** ONNX Runtime comes as a finished library from the server of the `ort` project while building, checked against the SHA-256 in that crate. `cargo deny` does not see it.
>
> **Accepted risks, added:** A feed that you follow can write about one of your topics to get its places. A flaw in ONNX Runtime would run with the rights of the app.

## How quality is measured

**The set:** 360 articles, 120 in each language, from at least 60 feeds, a third of which are not in the catalogue. About a tenth fit no topic well. The repository gets `crates/core/tests/triage/articles.json` with title, link, language and the right topics, and nothing else. Excerpts are loaded once to `testset/`, which git ignores, so whoever measures later gets fewer of them. That is why each number is also given for titles alone.

**Labelled by hand:** two agents label each article alone, following `docs/taxonomy.md` and without seeing any result. The owner decides where they differ. 40 of each language are for tuning. The other 240 are used once, for the final number.

**To reach, in each language, on those 240:**

| | At least |
|---|---|
| Of the topics that are given, how many are right (first level) | 80% |
| Of the articles with a topic, how many get the right one (first level) | 60% |
| The same two for the exact topic | reported, no mark |
| Difference between two languages | 10 points at most |

**And better than no model:** it must find at least 10 points more articles than the catalogue alone, at 80% right. Otherwise it is not worth 252 MB. Then Tasks 4 to 6 are dropped, 2a ships with the catalogue only, and the owner hears about it.

With 80 articles in a language, a result of 80% may be off by about 9 points either way. The report says so, and gives the misses by topic.

## Questions for the owner

"Yes" accepts the recommendation.

1. **Topics without a key first, your own AI second?** *Recommended: yes.* Price: your own AI comes one part later.
2. **Is the model downloaded only after a click that names the size?** *Recommended: yes.* The approved design has it on from the start. Price: whoever never clicks gets topics only for feeds of the catalogue.
3. **Does the model come from a release of our own repository?** You would upload it once, marked as a prerelease so that the updater never takes it for a version. *Recommended: yes.* Price: five minutes of yours. From Hugging Face it would cost nothing, but one more company would see the download.
4. **May the topics that the catalogue gives a feed count for its articles?** *Recommended: yes.* Price: an article off the usual subject of its feed can get a wrong topic.
5. **Are 80% right and 60% found enough, and is the model dropped if it is not 10 points better than the catalogue?** You would decide where two labels differ, about 45 minutes. *Recommended: yes.* Price: your time, and perhaps a 2a without a model.
6. **May ONNX Runtime, a C++ library, come into the app?** Only if the Rust one is too slow or fails in Task 1. *Recommended: yes.* Price: C++ in the process that holds your data, about 10 MB packed, and a file that is loaded while building.
7. **At most 3 of the 10 picks from one feed, also from an important one, while others are left?** *Recommended: yes.* Price: an important feed with 8 articles today gets 3 places at first, and the others through "Show more".
8. **Is the text for `docs/security.md` above approved?** *Recommended: yes.* Price: the two accepted risks in it.

## Global constraints

- All rules of `AGENTS.md`. SQL only in `store`, core without Tauri, every text in three languages, Rust returns codes.
- Without topics and without the model, Home behaves exactly as today. The tests of today's Home stay as they are.
- No test uses the internet or the real model. A `trait Embedder` has a fake one for tests.
- The model is never loaded on the main thread or while a database lock is held.
- Labels are facts about the article, chosen topics facts about the user: separate tables.
- Core still builds and passes its tests on macOS, Windows and Linux, with ONNX Runtime too.
- Migrations take the next free number, which is 016 today.
- `fastembed` without default features: never `hf-hub`, which would download by itself.

## Review focus

1. A whole library after the update: 100,000 articles stay usable while the last 30 days are labelled.
2. The first open in the morning, offline or before the refresh: Home still gets its picks and never waits for the labeller.
3. A story whose lead or shown text changes after it was labelled: the old topics must not stay.
4. The disk is full, or the app quits in the middle of the download: it goes on from there, and no half file is used.
5. A user with only one feed: it may fill all ten places.

Each has a test in its task.

## Order and ownership

```
1 measure ───────────────────────────> 5 labeller with the model ──> 6 switch in the UI ──> 7 the whole
2 topics and ranking in core ──> 3 topics in the UI                       ^
4 the download ───────────────────────────────────────────────────────────┘
```

1, 2 and 4 can start together. **After 2 and 3 the owner can already use it**, with the catalogue alone. 5 also needs 2.

| Task | Owns |
|---|---|
| 1 | `tests/triage/articles.json`, `docs/research/phase-2a-topics.md`; a branch `spike/phase-2a` that is never merged |
| 2 | core: migration, new `rank.rs`, `triage.rs`, `store/triage.rs`; `store/{home,merge,articles}.rs`, `home.rs`, `pipeline/refresh.rs`. `desktop/src/view.rs` |
| 3 | `desktop/src/{api,commands}.rs`, `ui/src/{api,topics,settings,starter,home,reader}/`, locales |
| 4 | core: new `model.rs` |
| 5 | core: new `embed.rs`, `starter/topic_vectors.bin`, `examples/topics.rs`, `Cargo.toml`, `deny.toml` if needed |
| 6 | `desktop/src/{backend,refresh}.rs`, `ui/src/topics/` |
| 7 | `docs/` |

## Contracts

```sql
-- About articles.
CREATE TABLE label (
    article_id BLOB NOT NULL REFERENCES article (id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,      -- 'topic'; 'tag' from 2b
    value      TEXT NOT NULL,      -- the topic's ID
    maker      TEXT NOT NULL,      -- 'catalogue', 'local'; 'ai' from 2b
    version    TEXT NOT NULL,      -- of model, vectors and limits
    confidence REAL NOT NULL,
    made_at    TEXT NOT NULL,
    PRIMARY KEY (article_id, kind, value, maker)
) STRICT, WITHOUT ROWID;
CREATE TABLE embedding (
    article_id BLOB PRIMARY KEY REFERENCES article (id) ON DELETE CASCADE,
    model      TEXT NOT NULL,
    scale      REAL NOT NULL,      -- the largest value of this vector, so none is cut off
    vector     BLOB NOT NULL       -- 384 signed bytes
) STRICT;
-- SHA-256 of what was labelled and of the labeller's version. Null: it waits.
ALTER TABLE article ADD COLUMN labelled BLOB;
-- About the user.
CREATE TABLE interest (
    id BLOB PRIMARY KEY, kind TEXT NOT NULL, value TEXT NOT NULL,   -- kind 'topic'; others from 2c
    updated_at TEXT NOT NULL, device_id BLOB NOT NULL, deleted_at TEXT,
    UNIQUE (kind, value)
) STRICT;
ALTER TABLE daily_pick ADD COLUMN reason TEXT;   -- JSON of Reason. Null for picks from before
```

Vectors take about 0.4 MB a day with 1,000 articles. An index for articles that wait has only leads.

```rust
// triage.rs
pub struct Topics { pub chosen: Vec<&'static str>, pub suggested: Vec<&'static str> }
pub struct LabelJob { pub article: Uuid, pub text: String, pub feed_topics: &'static [String], pub key: [u8; 32] }
pub struct TopicLabel { pub topic: &'static str, pub confidence: f32 }
pub struct Labeller;  // work(&self) -> Result<(), StoreError>; a second call makes the first go on

// rank.rs, without store or clock
pub struct Candidate { pub id: Uuid, pub feed: Uuid, pub site: String, pub published: Timestamp,
    pub first_seen: Timestamp, pub topics: Vec<TopicLabel>, pub important: bool, pub points: Option<u32> }
pub fn choose(candidates: &[Candidate], chosen: &HashSet<&str>, taken: &[(Uuid, String)],
    now: Timestamp, count: usize) -> Vec<(Uuid, Reason)>;

// home.rs
pub enum Reason { ImportantFeed, Topics { ids: Vec<String> } }   // at most two, the best first

// store/triage.rs
fn topics(&self) -> Result<Topics, StoreError>;
fn set_topics(&self, ids: &[String]) -> Result<(), StoreError>;          // an unknown ID is an error
fn label_jobs(&self, version: &str, limit: u32) -> Result<Vec<LabelJob>, StoreError>;
fn save_labels(&self, job: &LabelJob, labels: &[TopicLabel], vector: Option<&[f32]>) -> Result<bool, StoreError>;
    // false when the text changed meanwhile, and nothing is stored

// model.rs
pub enum ModelState { Missing, Loading { done: u64, total: u64 }, Ready, Off, Failed(ModelFault) }
pub enum ModelFault { Network, Disk, WrongFile, Crashed, TooOften }

// embed.rs
pub trait Embedder: Send { fn embed(&mut self, texts: &[String]) -> Result<Vec<[f32; 384]>, EmbedError>; }
pub fn topics_of(vector: &[f32; 384], feed_topics: &[String]) -> Vec<TopicLabel>;
```

Commands for the UI: `topics() -> { chosen, suggested, all, model }`, `set_topics(ids)`, `set_topic_model(on)`, `cancel_model()`, and the event `topics-changed`. None takes an address or a path.

When a pick is made, `choose` gets as `taken` the feed and site of what the day has already. Labels of `ai` replace all others of that article once 2b exists; until then `local` replaces `catalogue`.

---

### Task 1: Measure

A throwaway branch. Only the set and the report are merged.

- [ ] Collect the 360 articles and have them labelled as above. Commit the set **before** any model runs. A test holds its form: known IDs, 1 to 3 topics or none, no field with other text.
- [ ] Measure the catalogue alone. That is the number to beat.
- [ ] Measure both model files, with topic vectors from (a) the definition, (b) that and the three names, (c) that and the catalogue descriptions of the topic. Fit bonus, curve and limit on the 120 for tuning only.
- [ ] Measure texts in a second, time to load, peak memory, and memory 30 seconds after the model is dropped. Compare 8-bit vectors, with a scale each, to full ones: at least 98% of the same top 20.
- [ ] Give `tract-onnx` half a day with the same files. It wins if its vectors agree (cosine 0.999) and it does at least 50 texts a second.
- [ ] Run `cargo deny check` on the chosen crates, and note the growth of the app and the lowest macOS.
- [ ] Look at the 16 topics with at most one feed.
- [ ] Run the best variant once on the other 240. Write the report with all misses. **Stop and tell the owner if a mark is missed.** Commit: `docs: how well topics are recognised`.

### Task 2: Topics and ranking in core

- [ ] Write failing tests for `choose` in `rank.rs`: a chosen topic comes before none; one of the first level matches those below it, and not the other way round; many topics are worth no more than the best; the formula at its limits; 3 for a feed and for a site, also with those that are `taken`; `one_feed_alone_may_fill_all_places`; the order never depends on the order of the input; the hostile cases on places and dates.
- [ ] Write failing tests for the store in `tests/it/triage.rs`: labels from the catalogue; `Use::PageAlone` and a new owner get no bonus; a changed text or lead waits again; `save_labels` after a change stores nothing; topics survive an import, and a removed one keeps a marker; suggestions are the topics that at least two followed feeds have.
- [ ] Write failing tests for Home: without topics all is as before; the reason stays when the topic is removed; "Show more" goes on with the ranking; `closing_the_day_waits_for_labels_and_gives_up_after_the_limit`, with a limit of 50 ms; `home_never_waits_for_the_labeller`.
- [ ] Write a failing test for size: 100,000 articles, 3,000 candidates, Home at most 30 ms slower than before.
- [ ] Implement, with the migration's hash in `a_released_migration_never_changes`. Refreshing calls the labeller before `close_day`. Commit: `feat: rank Priority by topics`.

### Task 3: Topics in the UI

- [ ] Write failing tests: choose and remove with the keyboard only; a first-level topic shows that it includes the others; suggestions; an error keeps the choice on the screen; the first run stores its topics, and says so before "Start"; the reason in all three languages, two topics joined by `Intl.ListFormat`; the empty Priority offers "Choose topics"; the largest letters at 640 by 480.
- [ ] Write a failing test that a command with an unknown topic, or with more than 129, is refused.
- [ ] Implement, with samples in the sample API. Commit: `feat: choose topics`.

### Task 4: The download

`Fetcher::get_part` loads the files in parts of 4 MB to a `.partial` file in the data folder, so it can go on later. After the last part, the file is checked and renamed. The small files of the tokenizer ship with the app. If the server gives no parts, it ends with `Network`; Task 1 checks that with the real address.

- [ ] Write failing tests with wiremock: it goes on after a restart; cancelling keeps the part for a day, turning off deletes all; a changed file starts anew; a full disk; two calls make one download; progress is told at most once a second.
- [ ] Write the hostile tests of the table, and `a_server_that_sends_a_byte_a_second_ends`.
- [ ] Implement, commit: `feat: download the topic model on request`.

### Task 5: The labeller with the model

- [ ] Write failing tests with a fake `Embedder`: groups of 16, the newest first; it is dropped after a pause; an error leaves the catalogue's labels; turning it off stops after the group; two crashes turn it off; new vectors label the last 30 days again, and only those; reading and refreshing go on meanwhile.
- [ ] Write the hostile tests on texts, and `topic_vectors_belong_to_this_list`: the file names the SHA-256 of `topics.json` and of the model.
- [ ] Implement. `examples/topics.rs` makes the vectors, and measures the set again with the real model. It must give the numbers of Task 1. Commit: `feat: recognise topics on this computer`.

### Task 6: The switch

- [ ] Write failing tests: each `ModelState` and `ModelFault` has its text in three languages; the size stands on the button before anything is loaded; nothing is asked from the network until the click, also after an update; the state is right after a restart; closing the window does not end the download.
- [ ] Implement, commit: `feat: offer the topic model in Settings`.

### Task 7: The whole app

- [ ] With the packaged local build and a copy of a large library: an hour in the background, memory after labelling, a morning with 300 new articles, offline, and quitting in each phase. Write the numbers here.
- [ ] Run all suites and `scripts/check-rules.sh`.
- [ ] Update the design (sections 6, 8, 9 and 11), the glossary (your topics, confidence, labeller), the decisions and the roadmap. Put the approved text into `docs/security.md`, corrected where the code came out differently.

**For the owner:** upload the model file, then use it for a week. Each day, how many of the ten picks were worth it? Seven or more on most days, and 2b can begin.

## Open choices

| **[call]** | Alternative |
|---|---|
| The model runs in the app's process | A helper process: a crash ends only the helper, and memory comes back for sure. More to build and sign. Taken if Task 1 finds more than 300 MB left after the model is dropped |
| Weights fixed in code | Sliders. Nobody knows what 0.6 means |
| Old picks keep their place when better articles arrive | Changing the set under your eyes |
| No "wrong topic" button | It comes with the thumbs in 2c, which need the same place |
