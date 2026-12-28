# Phase 1a: Core Pipeline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tested Rust core that takes a feed link, fetches it safely, and stores clean articles with structured metadata and tags. No app window yet.

**Architecture:** One crate, `crates/core`, with no Tauri. Sources say what to fetch and parse the response; core fetches, extracts, converts to blocks and stores. A small developer command runs the whole path so results can be seen before the app exists.

**Tech Stack:** Rust 2024 edition, `tokio`, `reqwest` 0.13 (rustls), `feed-rs` 3.1, `dom_smoothie` 0.20, `rusqlite` 0.44 (bundled SQLite), `whatlang` 0.18, `jiff` 1.1, `uuid`, `url`, `serde`, `serde_json`, `encoding_rs`, `unicode-normalization`, `thiserror`. Tests: `wiremock` 0.6, `toml`. `jiff` replaces `chrono`, which is unmaintained (RUSTSEC-2026-0543). CI: `cargo-deny`.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 5 to 9, 15 and 16, and `docs/security.md`. Evidence: `docs/research/`.

**The rest of phase 1:** 1b the app, 1c all sources, 1d daily use. Each gets its own plan. Merging across sources, search, OPML, adaptive refresh, and keeping compressed original pages and images for 30 days are not in 1a. The last belongs to 1b, with the image cache.

## Global Constraints

- `crates/core` compiles on macOS, Windows and Linux and does not depend on Tauri.
- SQL appears only in `crates/core/src/store/`, always with parameters.
- No HTML leaves `extract`. Its output is blocks and plain text.
- Core returns codes and values, never sentences for the user.
- HTML is parsed only through `extract::parse_page`, which refuses dangerous nesting before the parser runs. Parsing 50,000 nested `<div>` takes 94 seconds in a debug build otherwise.
- After each task is implemented, run the `simplify` skill on its changes, then rerun the checks, before review.
- Dependencies: permissive, or MPL-2.0 unmodified. No GPL or AGPL.
- Never open the source of Chaski or Folo. No code is copied from `spikes/`; it may be read for ideas.
- Saved web pages are other people's work: keep them in the git-ignored `testset/`. Only links and short expected quotes are committed.
- Limits: feed 10 MB (30 MB since 2026-12-28), page 5 MB (both after decompression), 30 seconds, 5 redirects, 500 items per feed, 100 levels of nesting, 50,000 blocks and 200,000 parts per article, 150,000 tags and 150,000 attributes per page.
- Tags: at most 10 per article, 40 characters each. Site-wide: on more than half of a feed's recent items, with at least 10 items.
- User agent: `feedstone/0.1`. No personal details in any request.

## Review Focus

1. A page in Windows-1252 or without a declared encoding: accents in Spanish and Portuguese stay correct. (Task 6)
2. A feed that changes an item's ID or edits an old item: the article is updated, not duplicated, and stays read. (Task 5)
3. A page with 50,000 nested elements: refused or reduced to text quickly, without a stack overflow. (Task 2)
4. A link given as an IP address, such as `http://127.0.0.1/` or `http://[::ffff:10.0.0.1]/`: refused even though no DNS lookup happens. (Task 6)
5. A feed with no dates, or dates in 2099: items still sort sensibly, and nothing sticks to the top. (Task 4)

---

### Task 1: Workspace, CI and security checks

**Files:** Create `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `deny.toml`, `.github/workflows/ci.yml`, `scripts/check-rules.sh`, `scripts/test-check-rules.sh`; modify `.gitignore`.

**Interfaces:** Produces crate `feedstone-core` (library name `feedstone_core`) and `scripts/check-rules.sh [ROOT]`, which exits 1 on a violation.

- [x] **Step 1:** Write `scripts/test-check-rules.sh`. In temporary folders it asserts that `check-rules.sh` fails on: `"SELECT 1"` in `crates/core/src/fetch/x.rs`; `format!("SELECT {x}")` inside `store/`; a `tauri` dependency in `crates/core/Cargo.toml`; `dangerouslySetInnerHTML` in `ui/src/x.tsx`. It asserts success on a clean tree with a parameterised query in `store/`.
- [x] **Step 2:** Run `bash scripts/test-check-rules.sh`. Expected: FAIL, script not found.
- [x] **Step 3:** Create the workspace (`unsafe_code = "forbid"`), and `check-rules.sh` using `grep`. `.gitignore` gains `target/` and `testset/`.
- [x] **Step 4:** Write `deny.toml`: allow MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, CC0-1.0, CDLA-Permissive-2.0 and MPL-2.0; crates.io only, no git sources; deny known vulnerabilities. If a dependency needs another licence, stop and ask the owner.
- [x] **Step 5:** Write `ci.yml`: `cargo test -p feedstone-core --locked` on macOS, Windows and Linux; on Linux also `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo deny check` and both scripts. Every action is pinned to a commit hash, with `permissions: contents: read`.
- [x] **Step 6:** Run all of these locally. Expected: PASS. CI itself is confirmed only after the owner agrees to push.
- [x] **Step 7:** Commit `chore: add workspace, CI and rule checks`.

### Task 2: Blocks and the converter

**Files:** Create `crates/core/src/blocks.rs`, `crates/core/src/extract/{mod.rs,convert.rs}`; test `crates/core/tests/convert.rs`.

**Interfaces:** Produces:

```rust
pub const BLOCK_FORMAT: u32 = 1;
pub struct Block { pub id: u32, pub kind: BlockKind }          // id: position within this article version
pub enum BlockKind {
    Paragraph { text: Vec<Inline> }, Heading { level: u8, text: Vec<Inline> },
    List { ordered: bool, items: Vec<Vec<Block>> }, Quote { blocks: Vec<Block> },
    Code { language: Option<String>, text: String },
    Image { src: Url, alt: String, caption: Vec<Inline> },
    Table { rows: Vec<Vec<Cell>> }, Divider,
    Collapsible { summary: Vec<Inline>, blocks: Vec<Block> },
    Video { src: VideoRef }, Audio { src: Url },
}
pub struct Cell { pub header: bool, pub text: Vec<Inline> }
pub enum VideoRef { YouTube { id: String }, File { src: Url }, Link { url: Url } }
pub enum Inline { Text(String), Strong(Vec<Inline>), Emphasis(Vec<Inline>), Code(String),
    Link { url: Url, text: Vec<Inline> }, LineBreak, Sub(Vec<Inline>), Sup(Vec<Inline>) }
pub fn plain_text(blocks: &[Block]) -> String;
pub enum ExtractError { NoArticle, BotCheck, TooLarge, TooDeep }   // in extract/mod.rs; Task 3 uses it too
pub fn parse_page(html: &str) -> Result<Document, ExtractError>;    // in extract/mod.rs
pub fn convert(doc: &Document, base: &Url, keep: &dyn Fn(NodeId) -> bool) -> Vec<Block>;
pub fn convert_html(html: &str, base: &Url) -> Vec<Block>;          // everything kept; plain text if TooDeep or TooLarge
```

All types derive `Serialize`, `Deserialize`, `Clone`, `Debug`, `PartialEq`. `NodeId` and `Document` are the ones from `dom_smoothie::dom_query`. `convert` takes the parsed document, so the IDs that `keep` receives belong to the same tree.

- [x] **Step 1:** Write failing tests, one per row:

| Input | Expected |
|---|---|
| `<pre><code class="language-rust">a\n  b</code></pre>` | `Code { language: Some("rust"), text: "a\n  b" }` |
| `<picture><source srcset="/a.webp 1x"><img src="/a.jpg" alt="x"></picture>` | one `Image`, absolute `src` |
| `<img src="data:..." data-src="/real.jpg">` | `Image` with `/real.jpg` |
| `<details><summary>S</summary><p>T</p></details>` | `Collapsible` |
| `<u>word</u>` | plain text `word` |
| `<math><annotation encoding="application/x-tex">x^2</annotation></math>` | text `x^2` |
| `<iframe src="https://www.youtube.com/embed/dQw4w9WgXcQ?x=1">` | `Video { YouTube { id: "dQw4w9WgXcQ" } }` |
| `<iframe src="https://evil.example/">`, `<script>`, `<style>`, `<svg>`, `<button>`, `<select>`, `<textarea>`, `<input>` | nothing. A `<button>` in a heading keeps its text |
| A page inside one `<form>` | its content, without the controls |
| `<object data="x.svg">\forall</object>` | text `\forall`: the object gives nothing, what is inside it is converted |
| `<img data-src="/a.jpg"><noscript><img src="/a.jpg"></noscript>` | one `Image` |
| `<del>`, `<s>`, `<strike>` | nothing, because blocks cannot mark text as deleted. Their text stays inside `<pre>`, and everywhere when the page does not close all of them |
| `<div><del><p>old</del><p>new</div>`, also with `<s>`, `<strike>` and `<button>` | text `old`, `new`. One that holds a paragraph, heading, list, quote, table or `<pre>` is kept, because HTML may have ignored its closing tag |
| `<x-p>one.</x-p><x-p>two.</x-p>` | text `one. two.` |
| `<script type="math/tex">x^2</script>` | `Code("x^2")` |
| `<a href="javascript:alert(1)">t</a>`, also `data:`, `file:` and `JaVaScRiPt:` with a leading tab | text `t`, no link |
| `<img src="file:///etc/passwd">` and an SVG data URL | nothing |
| `<p onclick="x">&lt;script&gt;</p>` | text `<script>` |
| 50,000 nested `<div>` around `<p>t</p>` | `parse_page` gives `TooDeep` and `convert_html` gives text `t`, within 5 seconds in a debug build |
| The same with `<b>`, `<table><tr><td>`, `<ul><li>`, and wrongly nested `<a><b></a>` | the same time limit, no crash |
| 50,000 repeats of each: `<div></x>`, `<div/>`, `<div t='</div>'>`, `<div><!--</div>-->` | `TooDeep`: none of these really closes the `<div>` |
| `<p>`, then 500 different `<b c=N>`, then `<p>x` 8,000 times (36 KB) | `TooDeep`, quickly. Unguarded, HTML re-creates every open `<b>` in each paragraph: 4 million elements and 648 MB |
| An ordinary page with 5,000 unclosed `<p>` and `<li>`, and many `<br>` and `<img>` | parsed normally, not `TooDeep` |

- [x] **Step 2:** Run `cargo test -p feedstone-core --test convert`. Expected: FAIL to compile.
- [x] **Step 3:** Implement. In `parse_page`, make one linear pass over the tags before parsing and refuse pages nested deeper than 512 levels. Tags that HTML closes by itself, and tags that never have content, do not add depth. The pass must read attributes, comments, `<script>` and `<style>` as HTML does, and ignore closing tags that match nothing open. It also counts formatting tags still open (`a`, `b`, `i`, `font` and the others HTML re-creates), adds that number up at each tag that could re-create them, and refuses the page above a total of 200,000. In `convert`, walk with an explicit stack instead of recursion; beyond 100 levels, keep only text. Then time `parse_page` in a release build on 5 MB of the worst input you can find, and report it, with the peak memory.
  Limits, all in `extract`:

  | Limit | Value | Above it |
  |---|---|---|
  | Open elements | 512 | `TooDeep` |
  | Formatting tags HTML re-creates | 200,000, more for long attributes | `TooDeep` |
  | Parser steps over attributes, open elements and formatting | 100 million | `TooDeep` |
  | Different names of 8 or more bytes | 20,000 | `TooDeep` |
  | Tags in a page, counted as `<` | 150,000 | `TooLarge`; `convert_html` keeps the text |
  | Attributes in the tree of a page | 150,000 | the same |
  | Depth in `convert` | 100 | only text |
  | Containers inside each other | 16 | their content, without the container |
  | Blocks per article, counting nested ones | 50,000 | the rest is left out |
  | Parts per article: blocks, list items, rows, cells and pieces of text | 200,000 | the rest is left out |
  | Work in `convert`: 1 per element searched, 1 per byte of each link made or copied | 16 million | text stays; further links and media are left out |
- [x] **Step 4:** Run again. Expected: PASS.
- [x] **Step 5:** Add a test that runs `convert` on 20,000 random strings built from tag fragments with a fixed seed, asserting no panic and only http, https or mailto links. Run it. Expected: PASS in under 30 seconds.
- [x] **Step 6:** Commit `feat: convert pages to blocks through an allowlist`.

### Task 3: Choosing the article text

**Result:** step 6 removed `trafilatura`. `Mode::Both` keeps its name but now means `dom_smoothie` and then our own rules. The steps below are the plan as it was. See `docs/research/phase-1a-extraction.md`.

**Files:** Create `crates/core/src/extract/choose.rs`, `crates/core/src/extract/junk/{en,es,pt}.txt`, `crates/core/examples/score.rs`, `crates/core/tests/extraction/{main.rs,expectations.toml}`, `docs/research/phase-1a-extraction.md`.

**Interfaces:** Consumes `parse_page`, `convert`, `plain_text`, `ExtractError`. Produces:

```rust
pub struct Extracted { pub blocks: Vec<Block>, pub text: String }
pub enum Mode { SmoothieOnly, Both }
pub fn extract(html: &str, url: &Url, mode: Mode) -> Result<Extracted, ExtractError>;
pub fn more_complete(page: Extracted, feed: Extracted) -> Extracted;
```

- [x] **Step 1: Build the test set before writing any rule.** Reuse the 50 phase 0 links and add 24 new ones: 12 Spanish and 12 Portuguese. Save pages in `testset/`. For each page, read the original and write 3 to 6 `keep` quotes (first and last paragraph always included) and 2 to 4 `drop` quotes, without running an extractor first. Mark the 24 new pages `holdout = true`: rules are never tuned on them.

```toml
[[page]]
url = "https://..."
lang = "es"
holdout = false
keep = ["..."]
drop = ["..."]
```

- [x] **Step 2:** Write `score.rs`. A page is good when every `keep` is present and every `drop` absent, comparing letters and digits only. Print good pages by language, for tuning and holdout separately, plus counts of code, image and table blocks. Run with `Mode::SmoothieOnly` and record it as the baseline.
- [x] **Step 3:** Write failing tests on small handmade pages: junk after the last agreed paragraph is dropped; a paragraph kept by one library between two agreed ones is kept; code and images between agreed paragraphs are kept; an introduction list between the `h1` and the first agreed paragraph is kept; `Continúa después de la publicidad` and `Continua após a publicidade` are dropped; a page saying `Checking your browser` with no article returns `BotCheck`.
- [x] **Step 4:** Implement `Mode::Both` with these starting rules, tuned on the tuning pages only:
  1. List the page's leaf blocks in order. A library votes for one when its output contains that block's text, comparing letters and digits only.
  2. Two votes: keep. No votes: drop, apart from rules 4 and 5.
  3. One vote: keep if it lies between two kept blocks inside their closest shared container. At the edges, drop.
  4. Code, images and tables: keep if `dom_smoothie` kept them, or if they lie between two kept blocks.
  5. Between the `h1` and the first kept block: keep paragraphs and lists longer than 40 characters, unless mostly links.
  6. Finally, drop short blocks matching a phrase in the junk files.

  `trafilatura` parses the page itself, so call `parse_page` first and stop if it refuses.
- [x] **Step 5:** Run `cargo test -p feedstone-core --test extraction`. Expected: PASS, with a test count above zero. Run `score` in both modes and write the results down.
- [x] **Step 6: Decide.** Keep `trafilatura` if `Both` beats `SmoothieOnly` by at least 10 points of good pages on the holdout set without losing code blocks. Otherwise remove it and apply rules 5 and 6 to `dom_smoothie` alone. If the result misses 80% in any language, record it, tell the owner at the end, and continue.
- [x] **Step 7:** Commit `feat: choose article text with two extractors`.

### Task 4: Metadata and publisher tags

**Files:** Create `crates/core/src/extract/{metadata.rs,tags.rs}`; test `crates/core/tests/metadata.rs`.

**Interfaces:** Produces:

```rust
pub enum Origin { JsonLd, Meta, Feed, Markup, Detected }
pub struct Sourced<T> { pub value: T, pub origin: Origin }
pub struct ArticleDate { pub at: jiff::Timestamp, pub exact: bool }   // exact: the source gave a time and an offset
pub struct Metadata {
    pub title: Option<Sourced<String>>, pub authors: Option<Sourced<Vec<String>>>,
    pub published: Option<Sourced<ArticleDate>>, pub updated: Option<Sourced<ArticleDate>>,
    pub description: Option<Sourced<String>>, pub image: Option<Sourced<Url>>,
    pub language: Option<Sourced<String>>, pub site_name: Option<Sourced<String>>,
    pub section: Option<Sourced<String>>, pub kind: Option<Sourced<String>>,
    pub canonical: Option<Sourced<Url>>, pub word_count: u32,
}
pub struct PublisherTag { pub display: String, pub key: String }   // key: lower case, no accents
pub fn page_metadata(doc: &Document, url: &Url, text: &str) -> Metadata;
pub fn merge(page: Metadata, feed: Metadata) -> Metadata;          // JsonLd > Meta > Feed > Markup; dates: see step 3
pub fn sort_date(m: &Metadata, first_seen: jiff::Timestamp) -> jiff::Timestamp;
pub fn page_tags(doc: &Document, url: &Url) -> Vec<PublisherTag>;
pub fn clean_tags(raw: impl IntoIterator<Item = String>) -> Vec<PublisherTag>;
```

- [x] **Step 1:** Write failing tests:

| Input | Expected |
|---|---|
| JSON-LD author `Kristina Völk`, meta author `https://www.facebook.com/bbcnews` | authors `["Kristina Völk"]`, origin `JsonLd` |
| Only a link as author | `None` |
| JSON-LD inside `@graph`, authors as an array of objects | both names, in order |
| Two articles in JSON-LD, one matching the page's link | only the matching one is used |
| Updated before published | `updated` is `None` |
| Published in 2099, or missing | `sort_date` returns `first_seen` |
| `2026-12-27T10:00:00-03:00` | `13:00` UTC |
| `lang="en"` on a long Spanish text | language `es`, origin `Detected` |
| Canonical link on another site | `None` |
| Title of 10,000 characters | cut to 500 |
| Tag link `ai 2,369` inside a `rel="tag"` link | `ai` |
| `web 2.0` and `python 3` as feed categories | unchanged |
| `IA`, `ia`, `Ía` | one tag, first spelling shown |
| 40 tags, or one of 41 characters | first 10 kept; the long one dropped |
| Header `keywords` | ignored |
| Tag `<img src=x onerror=...>` | stored as plain text, never parsed |
| Broken JSON-LD, or 5 MB of it | no error; other places still used |

- [x] **Step 2:** Run `cargo test -p feedstone-core --test metadata`. Expected: FAIL to compile.
- [x] **Step 3:** Implement. `Document` is the one from `dom_smoothie::dom_query`; Task 8 gets it from `parse_page`, and tests may build it directly. Remove accents with `unicode-normalization`. Counters are removed only from `rel="tag"` links: when the number has a thousands separator or is in parentheses, or when the page has at least two different `rel="tag"` links, all of them end in a number, and not all of those are years. So `Boeing 737` and `Ley 155` stay. A date without a time is midnight UTC with `exact: false`, so the UI can show it as a plain date. An exact date replaces a more trusted one that is not exact only when they are less than 24 hours apart, within a page and in `merge`; a date in markup never replaces one from JSON-LD or `meta`. Page addresses are compared without fragment and tracking parameters.
- [x] **Step 4:** Run again. Expected: PASS.
- [x] **Step 5:** Commit `feat: collect article metadata and publisher tags`.

### Task 5: Storage

**Files:** Create `crates/core/src/store/{mod.rs,migrations.rs,articles.rs,feeds.rs}`, `crates/core/src/store/sql/001_initial.sql`; test `crates/core/tests/store.rs`.

**Interfaces:** Consumes `Block`, `Metadata`, `PublisherTag`. Produces:

```rust
pub struct Store { /* private */ }
pub struct NewItem { pub feed_id: Uuid, pub item_key: String, pub link: Option<Url>,
    pub metadata: Metadata, pub tags: Vec<PublisherTag>, pub blocks: Vec<Block>, pub text: String }
pub struct Feed { pub id: Uuid, pub url: Url, pub title: String }   // Debug leaves out the address
pub enum ContentSource { Feed, Page }
pub struct Skipped { pub articles: usize, pub feeds: usize }
pub struct FeedVersion(/* private */);                              // Copy, PartialEq
pub enum Saved { Created(Uuid), Updated(Uuid), Unchanged(Uuid) }
impl Store {
    pub fn open(path: &Path) -> Result<Store, StoreError>;
    pub fn add_feed(&self, url: &Url, title: &str) -> Result<Uuid, StoreError>;
    pub fn feed(&self, id: Uuid) -> Result<Option<Feed>, StoreError>;
    pub fn feeds(&self) -> Result<Vec<Feed>, StoreError>;
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError>;
    pub fn save_page(&self, article: Uuid, loaded_for: FeedVersion, metadata: Metadata,
        tags: Vec<PublisherTag>, blocks: Vec<Block>, text: String) -> Result<(), StoreError>;
    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError>;
    pub fn latest(&self, limit: u32) -> Result<Vec<ArticleSummary>, StoreError>;
    pub fn mark_read(&self, id: Uuid) -> Result<(), StoreError>;
    pub fn fetch_state(&self, feed: Uuid) -> Result<FetchState, StoreError>;  // etag, last_modified, next_at, failures
    pub fn set_fetch_state(&self, feed: Uuid, s: &FetchState) -> Result<(), StoreError>;
}
pub fn normalize_link(url: &Url) -> String;
```

`Article` holds the ID, feed ID, item key, link, metadata, tags, blocks, `content_source: ContentSource`, `page_outdated: bool` and `feed_version: FeedVersion`. `ArticleSummary` holds the ID, title, site name, sort date, read state and tags. Both list only tags that are not site-wide.

An article has two stored versions, what its feed says and what its page says, each with its own metadata, tags, blocks and text. Neither replaces the other. `item` stores a fingerprint of the feed's last entry (normalized link, metadata, tags and blocks), and `save_item` compares with that.

`save_page` receives the raw values of the page, not combined with the feed's. `article()` combines both when reading: metadata through `merge`, the feed's tags and then the page's, and the blocks of the version that `more_complete` prefers, with its word count. The title, site name, sort date and authors that lists use are worked out again on every save. So an edit in the feed shows at once. Only the feed's tags count for the site-wide rule, and a hidden tag stays stored.

`content_source` is `Page` once a page was saved, even when the feed's text is the more complete one, so that it is not loaded again each time. `loaded_for` is the `feed_version` of the `Article` for which the page was loaded. While it differs from the current one, `page_outdated` is true. When the page may then be that of another story, the article is shown as if it had no page: `content_source` is `Feed`, and `page_outdated` stays true. See the notes at the end of Task 8.

An item belongs to the article of an earlier item of the same feed. The first match wins:

1. The same ID, and clearly the same story: the same title, or the same link and the same known date.
2. The normalized link and the title match, ignoring case and repeated spaces in the title, and the published dates are equal or one is missing. Without a title there is no such match.
3. The same ID, unless it is clearly another story: the link leads to another page, the title or the date changed, and the date is not the same. That is a new article, and the old one stays as it is. When it may be another story but nobody can tell, the article is updated, unless it is saved.
4. The same title and exact date, and a link that differs only in its query. Only for an ID that is new, and not when the document has two such entries.

Items of one document that share an ID get different keys from the feed source: see Task 7.

When an edited entry is clearly the same story (the same title, or the same page and date) and has less than half the letters that are stored, the stored blocks and text stay, and the rest is updated. Otherwise the new text wins, so a story never shows the text of another. A change in only the fragment or tracking parameters of a link is `Unchanged`, but the new link is stored.

`latest` and `feeds` leave out rows that cannot be read. `Store::skipped() -> Skipped { articles, feeds }` tells how many the last call of each left out. An unchanged entry repairs a damaged article, and a damaged page counts as not loaded. A damaged link, title or date by which an item is matched, or a damaged `article_content.entry`, only counts as missing, so it never blocks its feed or its article.

Tables: about articles `feed`, `article`, `article_content`, `article_author`, `article_tag`, `item`; about the user `subscription`, `item_state`; local `fetch_state` and `device`, which holds this device's ID. User tables have a UUIDv7 ID, `updated_at`, `device_id` and `deleted_at`. `item` links a feed's entry to an article, so 1c can merge sources without a new design.

Notes from Task 2: `convert` asks `keep` about every element and text node, and `false` drops it with everything inside. `parse_page` returns `TooLarge` for a page with too many tags or attributes; its length in bytes is limited by the fetch.

- [x] **Step 1:** Write failing tests: saved metadata, origins, authors in order, tags and blocks read back equal; the same item twice is `Unchanged`; an edited item is `Updated` and stays read; a new item ID with the same normalized link and title gives no second article, also when a feed changes all its IDs; ten podcast entries that link to one page, and changelog entries that differ only in the fragment, stay apart; `save_page` keeps the read state and the feed's version; after it, an unchanged entry is `Unchanged`, and an edited one shows its new title, date and tags at once, keeps the page and sets `page_outdated`, which the next `save_page` clears; a page loaded before an edit is saved but outdated; the more complete text is shown, also after either side changes; saving pages never changes which tags are site-wide; feeds, and an article's link, feed and item key, read back equal; `normalize_link` removes `utm_*`, `fbclid` and the fragment but keeps `?id=5`; a title of `'); DROP TABLE article;--` reads back unchanged; a tag on 6 of 10 items is hidden and on 5 of 10 is shown, and with 9 items nothing is hidden; opening a version 1 database with a test-only second migration keeps the data and leaves a backup file beside it; if that migration fails, the version 1 data still opens; `latest` orders by `sort_date`; episodes with one link and one title stay apart by date; an ID that comes back for another story gives a new article and keeps the old one; an excerpt never replaces the full text; a damaged article or feed is left out and counted, and an unchanged entry repairs the article; an unusable file or folder in the place of the backup does not stop the app from opening, but a failed backup stops the migration; a migration that breaks a reference changes nothing, but one that was broken before does not stop it; stories that share an ID or a link, one of them undated, are neither lost nor doubled over several refreshes; a story never shows the text of another with its ID; only the owner can read the database and its backups.
- [x] **Step 2:** Run `cargo test -p feedstone-core --test store`. Expected: FAIL to compile.
- [x] **Step 3:** Implement. `normalize_link` builds on `extract::metadata::without_tracking`, which removes the fragment and tracking parameters. On open: WAL, foreign keys on, `SQLITE_DBCONFIG_DEFENSIVE` on, `SQLITE_DBCONFIG_TRUSTED_SCHEMA` off. Never enable extension loading. The database and its backups are created for their owner only. A backup is written under another name and then renamed, and `PRAGMA foreign_key_check` runs before and after a migration, which fails only on new breaks. Site-wide tags are worked out when reading, over the feed's latest 50 items, so the rule can change without touching stored data.
- [x] **Step 4:** Run the tests and `scripts/check-rules.sh`. Expected: PASS.
- [x] **Step 5:** Commit `feat: store articles, metadata and read state`.

### Task 6: Safe fetching

**Files:** Create `crates/core/src/fetch/{mod.rs,address.rs,client.rs}`; test `crates/core/tests/fetch.rs`.

**Interfaces:** Produces:

```rust
pub struct Request { pub url: Url, pub max_bytes: usize, pub etag: Option<String>, pub last_modified: Option<String> }
pub struct Response { pub final_url: Url, pub status: u16, pub body: String,
    pub etag: Option<String>, pub last_modified: Option<String>, pub retry_after: Option<Duration> }
pub enum FetchError { BlockedAddress, BadScheme, TooLarge, TooManyRedirects, Timeout, Status(u16), Network }
pub fn is_public(ip: IpAddr) -> bool;
pub struct Fetcher { /* private */ }
impl Fetcher {
    pub fn new(allowed_private_hosts: HashSet<(String, u16)>) -> Fetcher;
    pub async fn get(&self, req: Request) -> Result<Response, FetchError>;
}
```

- [x] **Step 1:** Write failing tests for `is_public`. False for `127.0.0.1`, `10.0.0.1`, `172.16.0.1`, `192.168.1.1`, `169.254.169.254`, `100.64.0.1`, `0.0.0.0`, `224.0.0.1`, `255.255.255.255`, `::1`, `fe80::1`, `fc00::1`, `::ffff:10.0.0.1`, `64:ff9b::a00:1`. True for `1.1.1.1` and `2606:4700::1111`.
- [x] **Step 2:** Write failing `wiremock` tests, allowing only that server's host and port: `http://127.0.0.1:<other port>/`, `http://localhost/` and `http://2130706433/` are `BlockedAddress`; a redirect to `http://169.254.169.254/` is `BlockedAddress`; a redirect to `file:///etc/passwd` is `BadScheme`; a sixth redirect is `TooManyRedirects`; a small gzip file that expands past the limit is `TooLarge`; a Windows-1252 page declared in the header, and one declared only in a `meta` tag, both give `Año`; a 304 returns status 304; `Retry-After: 120` is read; a request sends no cookie or referrer; with `http_proxy` set to a local listener, the listener receives nothing (run this one in a child process that has the variable set).
- [x] **Step 3:** Run `cargo test -p feedstone-core --test fetch`. Expected: FAIL to compile.
- [x] **Step 4:** Implement. Use `redirect::Policy::none()` and follow redirects ourselves, checking each hop. A custom `dns::Resolve` returns only public addresses, so the checked address is the one connected to. Addresses written directly in a link skip DNS, so check those before every request. Call `.no_proxy()`: without it, `reqwest` still obeys `http_proxy` and similar variables, and the proxy would skip the address checks. Count bytes after decompression while streaming. Read a `meta` charset from the first 1,024 raw bytes, without parsing the page.
- [x] **Step 5:** Run again. Expected: PASS.
- [x] **Step 6:** Commit `feat: fetch with size, redirect and address limits`.

### Task 7: Source contract and feeds

**Files:** Create `crates/core/src/sources/{mod.rs,feed.rs,discover.rs}`; test `crates/core/tests/sources.rs`, samples in `crates/core/tests/feeds/` (handmade, not copied from sites).

**Interfaces:** Consumes `Request`, `Response`, `parse_page`, `convert_html`, `clean_tags`, `Metadata`. Produces:

```rust
pub const CONTRACT_VERSION: u32 = 1;
pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    fn recognises(&self, link: &Url) -> bool;
    fn plan(&self, link: &Url) -> Vec<Request>;
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError>;
}
pub struct ParsedFeed { pub title: String, pub site: Option<Url>, pub items: Vec<ParsedItem> }
pub struct ParsedItem { pub key: String, pub link: Option<Url>, pub metadata: Metadata,
    pub raw_tags: Vec<String>, pub blocks: Vec<Block>, pub is_excerpt: bool }
pub enum SourceError { NotAFeed, Malformed }
pub fn discover(html: &str, base: &Url) -> Vec<Url>;
```

A source receives no fetcher, store or key. That is what makes it plugin-shaped.

`ParsedItem::key` differs between the items of one document. Items that share an ID, or a link when they have no ID, get more in their key: first the link, and then the date and title.

- [x] **Step 1:** Write failing tests: RSS, Atom and JSON Feed samples each give the title, link, authors, dates, tags and blocks expected; Atom `term` and RSS `category` both become tags; an item with only a short description has `is_excerpt = true`; a script in feed content never appears in blocks; an XML file with an external entity pointing to `file:///etc/passwd` does not include that file, and one with nested entity expansion finishes within 5 seconds; 600 items give 500; an item without ID or link still gets a stable key; `discover` finds relative and absolute feed links in page order; a normal page is `NotAFeed`.
- [x] **Step 2:** Run `cargo test -p feedstone-core --test sources`. Expected: FAIL to compile.
- [x] **Step 3:** Implement with `feed-rs`, turning off its own HTML sanitizing, because `convert_html` is the only path to blocks. `Response.body` is always UTF-8, but its XML may still declare another encoding, and `feed-rs` would apply it again: remove the declaration first, and test it with `Año` in an ISO-8859-1 feed.
- [x] **Step 4:** Run again. Expected: PASS.
- [x] **Step 5:** Commit `feat: add source contract and feed source`.

`discover` returns addresses to try, the most likely first: the feeds that the page declares, then at most two of its links that look like feeds (the words `rss`, `feed` or `atom` in the relation, class, title or address), then `/feed`, `/rss`, `/index.xml`, `/feed.xml` and `/atom.xml` on the same site. Only declared feeds are certain to be meant as feeds, so Task 8 tries at most 5 and stops at the first that parses.

### Task 8: The whole path

**Files:** Create `crates/core/src/pipeline.rs`, `crates/core/examples/read.rs`; test `crates/core/tests/pipeline.rs`; modify `docs/roadmap.md`, `AGENTS.md`.

**Interfaces:** Consumes everything above. Produces:

```rust
pub struct Refresh { pub created: u32, pub updated: u32, pub unchanged: u32 }
pub async fn subscribe(link: &Url, f: &Fetcher, s: &Store) -> Result<Uuid, PipelineError>;
pub async fn refresh(feed: Uuid, f: &Fetcher, s: &Store) -> Result<Refresh, PipelineError>;
pub async fn load_full(article: Uuid, f: &Fetcher, s: &Store) -> Result<(), PipelineError>;
pub fn is_due(state: &FetchState, now: Timestamp) -> bool;
```

- [x] **Step 1:** Write failing `wiremock` tests: subscribing to a page's address finds its feed; a second refresh sends the ETag and changes nothing on 304; `load_full` replaces an excerpt with the page, shows merged metadata and the tags of both; a refresh after it keeps the page; an edited entry makes the next `load_full` fetch the page again; a bot check, a 403 or a shorter page keeps the feed's text; a 500 keeps old items and sets a later `next_at`; `Retry-After` is respected; a page redirecting to another site never replaces the article's text, but a link that already led to another site may redirect.
- [x] **Step 2:** Run `cargo test -p feedstone-core --test pipeline`. Expected: FAIL to compile.
- [x] **Step 3:** Implement. Backoff after failures: 30 minutes, doubling up to 24 hours. Also:
  - `refresh` gets the feed's link from `Store::feed`. `load_full` gets the article's link from `Store::article`, and saves the page's own values with `save_page`, giving back the article's `feed_version`. The store combines them with the feed's. It fetches when `content_source` is `Feed` or `page_outdated` is true.
  - HTTP failures arrive as `Ok(Response)` with an empty body, so check `status` first. Cap `Retry-After` at 24 hours.
  - Store `etag` and `last_modified` only when `final_url` has the same origin as the feed's link. Test it with a feed that redirects to another site.
  - Keep the feed's link as the user gave it. `final_url` no longer has a user name or password.
  - Refuse a page only when the article's link was on the feed's own site and the final address is on another. A link that already pointed to a third site may pass through a shortener or a feed service, so its final page is accepted.
  - `subscribe` tries at most 5 of the feeds that `discover` returns, and keeps the first that parses.
  - The `Fetcher` allows no private hosts. Allowing one for a single feed comes in 1c, with its own `Fetcher`, so that no other feed can use the permission.
- [x] **Step 4:** Run the full suite and `scripts/check-rules.sh`. Expected: PASS.
- [x] **Step 5:** Write `read.rs`: `cargo run --example read -- <link>` subscribes, loads the newest 3 articles, and prints their metadata, tags and text using a temporary database.
- [x] **Step 6:** Run it on `https://simonwillison.net/`, `https://www.xataka.com/` and `https://diolinux.com.br/`. Expected: readable text, correct authors and dates, sensible tags. Record what is wrong instead of adjusting expectations.
- [x] **Step 7:** Add build and test commands to `AGENTS.md`, tick 1a in the roadmap, and commit `feat: connect fetching, extraction and storage`.

Added after the review of Task 8:

- **Redirects within the feed's own site.** A page that lands on the first page of the site or of a language, also as an index file, is refused (`HomePage`). Another redirect is refused (`OtherPage`) when the page's canonical link is such a page, when the address is that of a login, an app or an error, or when nothing shows that it is the article: a shared word in the titles or addresses, the same last part of the address, or, when a title says nothing, the number of a post, as in `/p/77`. The entry then keeps the feed's text and does not count as loaded.
- **A site that moved.** `FetchState::moved_to` holds the site that the feed's link redirects to, without the path. It counts as the feed's own site.
- **Only HTML and XHTML are pages** (`NotAPage`). A PDF is refused whatever its declared type and, without a type, so is a body with control characters.
- **Another story under one ID** is a new article, unread, and never deletes what is stored. An entry with the same title stays one article whatever its link, because links may hold a token that always changes.
- **Edits never add articles without end.** Links that differ only in their query count as the same page here. The same ID with the same date is no proof of another story, because many sites build the address from the title, so a corrected headline changes both. Such an entry, and one whose title and date both change at the same page, updates its article. A saved article is left as it is, and the entry becomes a new one, once. So two stories of one day that share an ID can replace each other when they are not saved. The coordinator chose this for now, and the owner still has to confirm it.
- **A page is never shown under another story.** An outdated page stays stored, but the article is shown with only what the feed says while its link leads to another page, or its title and date both changed. When the links differ in their query, a new title or date is enough. With the same title and the same known date the page is shown whatever the link, because a post that moved may have no page that works. `article_content.entry` holds the link, title and date that a page was loaded for.
- **Entries without a stable ID** whose link holds a token are found by their title and exact date. `Store::save_items` saves all entries of a document, and keeps two apart that differ only in the query, as `?p=1` and `?p=2` do. A date without a time is not enough.
- **Entries without a title** that share an ID or a link, and a date or none, also get a hash of their text in their key.
- **Refreshes that overlap.** `Store::finish_fetch` leaves out the ETag and date when another fetch changed the feed's state in the meantime, so the next one reads everything.
- **Disk.** One feed may add 50 MB in 24 hours (`MAX_NEW_CONTENT`): blocks, text, metadata, tags, links and keys. An entry above that is `Saved::LeftOut`, the ETag is not stored, and the entry comes in later. An article counts once, at its latest size.
- **Subscribing** reports why a feed that the page declares failed.
- `is_due` says whether to refresh a feed. A `next_at` more than 24 hours ahead comes from a wrong clock and counts as due.

Known, and left for later:

- A feed that moved to another address doubles its entries that have no ID and a relative link, because their key is built from the new address (`sources/feed.rs`).
- Edits still add articles when an undated entry changes its title and its page at once, or an entry without a title its date and its page. Nothing then connects it to the old one but the ID.
- Entries without a stable ID add articles at each refresh when their links hold a token and two of them have the same title and date.
- A post that differs from an older one only in the query of its link, as `?p=1` and `?p=2`, replaces it when the feed no longer has the older one and the title and exact date are the same. This also applies to entries with a stable ID.
- Undated stories that use one ID in turn, each in another version of the feed, become one article, and the later one wins. Entries with one ID in the same version stay apart.
