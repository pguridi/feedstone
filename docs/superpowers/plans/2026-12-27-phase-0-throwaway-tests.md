# Phase 0: Throwaway Tests Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Answer four technical questions that phase 1 and 2 depend on, with measurements instead of guesses.

**Architecture:** Four independent programs under `spikes/`, each a standalone crate with its own `Cargo.toml`. They live only on the branch `spike/phase-0`, which is never merged. What survives is one results document on the docs branch.

**Tech Stack:** Rust 1.100, Tauri 2.13.1, `tiny_http`, `fastembed` 8, `rusqlite` (bundled), `dom_smoothie` 0.20.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md`, sections 7, 8, 9 and 13, and `docs/security.md`.

## Global Constraints

- Throwaway code: no unit tests, no polish, nothing copied into product code later. Each program's pass criteria are its test.
- Pin Tauri to stable 2.x (`=2.13.1`; the design needs 2.12.1 or later). `cargo add tauri` without a version picks a 3.0 alpha.
- Permissive licences only, including model licences. No GPL or AGPL. Do not open Chaski or Folo source.
- Downloaded pages and models stay out of git: `spikes/.gitignore` contains `target/`, `cache/` and `*.sqlite`.
- Take timings in release builds, with nothing else building. Downloads and accuracy checks may run in parallel; timings may not.
- Each measuring program finishes in about a minute, not counting builds and downloads.
- Report failures as failures. A missed threshold is a useful result, not something to tune away.

## Review Focus

- Wrapper page asked for an invalid video ID: refuses with 404 and never echoes the input (Task 1).
- Leaving fullscreen with Esc, and entering it when the app window is already fullscreen: returns to the same window state (Task 1).
- Portuguese and Spanish scoring well only because English carries the average: accuracy is reported per language (Task 2).
- A first query right after launch, before the disk cache is warm: measured separately (Task 3).
- Pages with code blocks and tables, common in developer articles: checked explicitly for loss (Task 4).

---

### Task 1: YouTube player

**Question:** Can YouTube play inline with fullscreen while its frame stays cut off from the app?

**Files:**
- Create: `spikes/.gitignore`, `spikes/youtube/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/main.json,src/main.rs}`, `spikes/youtube/ui/{index.html,main.js}`

**Interfaces:**
- Produces: a packaged `.app`, and pass or fail for each check below.

- [ ] **Step 1: Create the branch and the app**

  `git switch -c spike/phase-0` from `docs/v1-design`. Static HTML and JS, no bundler, `withGlobalTauri: true`. CSP: `default-src 'self'; connect-src ipc: http://ipc.localhost; frame-src http://127.0.0.1:*`. The capability covers window `main` only, with no `remote` entry. Declare the commands with `AppManifest::commands` in `build.rs`.

- [ ] **Step 2: Add the loopback server in `main.rs`**

  `fn start_player_server() -> std::io::Result<u16>` binds `127.0.0.1:0` with `tiny_http` and returns the port. It serves only `GET /player?v=<id>`, where the ID matches `^[A-Za-z0-9_-]{11}$` and the Host header is `127.0.0.1:<port>`. Everything else gets an empty 404. The page holds one iframe to `https://www.youtube-nocookie.com/embed/<id>` with `allowfullscreen` and `referrerpolicy="strict-origin-when-cross-origin"`.

- [ ] **Step 3: Add the isolation canary**

  - Command `canary(source: String)` appends to a list. Command `canary_log() -> Vec<String>` returns it.
  - `main.js` calls `canary("main")` at start. This is the control: it must appear.
  - The wrapper page, which has the same standing as any remote frame, tries `window.__TAURI_INTERNALS__?.invoke("canary", {source: "frame"})`. It then posts a hand-built `canary` message to each handler in `window.webkit?.messageHandlers`, and shows what it found and any errors as text.
  - Below the player, `main.js` shows the canary list, refreshed every second.

- [ ] **Step 4: Check the server by hand**

  Run the app, then with its printed port, run `curl -s -o /dev/null -w '%{http_code}'` against: `/player?v=M7lc1UVf-VE` → 200; `/player?v=<script>` → 404; `/` → 404; a valid path with `-H 'Host: evil.test'` → 404.

- [ ] **Step 5: Build the packaged app**

  Run: `pnpm dlx @tauri-apps/cli@2 build --bundles app`, from `spikes/youtube`. Expected: a `.app` under `src-tauri/target/release/bundle/macos/`.

- [ ] **Step 6: Check it in the packaged app** (the owner confirms playback and fullscreen by eye)

  | Check | Pass |
  |---|---|
  | Video `M7lc1UVf-VE` | Plays with sound, no Error 153 |
  | Fullscreen by button, leave by Esc and by button | Returns to the same place and size |
  | Same, with the app window already fullscreen | App stays fullscreen afterwards |
  | Canary list | Shows `main`, never `frame` |
  | Scroll the page while it plays | Player moves with the content |

  Repeat with `sandbox="allow-scripts allow-same-origin allow-presentation allow-popups"` on the outer iframe, and record whether playback and fullscreen survive.

- [ ] **Step 7: If playback, fullscreen or the canary fails, test the fallback**

  A second window, label `player`, in no capability, loading the same wrapper page. Repeat the first four checks.

- [ ] **Step 8: Commit** `spike: youtube player isolation and fullscreen`

---

### Task 2: Embedding model

**Question:** Which local model is good enough in English, Spanish and Portuguese, and how heavy is it?

**Files:**
- Create: `spikes/embed/{Cargo.toml,src/main.rs,data/topics.json,data/items.json}`

**Interfaces:**
- Produces: a results table, and one recommended model with its dimension. Task 3 measures both 384 and 768, so it does not wait for this.

- [ ] **Step 1: Write the data**

  - `topics.json`: 12 topics as `{id, description}`, with a one-sentence English description each: rust, ai, databases, web, security, devops, local-first, design, hardware, programming-languages, open-source, careers.
  - `items.json`: 108 items as `{id, lang, topic, pair, text}`. For each topic, 3 invented articles (title plus a two-sentence excerpt), each written in `en`, `es` and `pt`, sharing a `pair` value. Do not name the topic in at least one of the three. Write this before running any model, and do not edit it afterwards.

- [ ] **Step 2: Check licences and sizes**

  Read each model card on Hugging Face. Candidates: `MultilingualE5Small` (384), `ParaphraseMLMiniLML12V2Q` (384), `MultilingualE5Base` (768). Drop any without a permissive licence. EmbeddingGemma is left out because it uses Google's own Gemma terms.

- [ ] **Step 3: Write the program**

  `cargo run --release -- <model>` runs one model and prints one JSON line. E5 models need the prefix `query: ` on topics and `passage: ` on items; the paraphrase model takes none. Similarity is cosine. Metrics:
  - `top1_{en,es,pt}`: share of items whose nearest topic is the right one.
  - `pair_recall`: for each `es` and `pt` item, whether its `en` twin is the nearest English item.
  - `items_per_sec`: over the items repeated to 1,000, batch size 32, after one warm-up batch.
  - `peak_rss_mb` from `getrusage`, and `download_mb` from the cache folder.

- [ ] **Step 4: Download all models in parallel, then run them one at a time**

  Pass criteria: every `top1` at least 0.75, no language more than 0.10 below English, `pair_recall` at least 0.90, at least 20 items per second, peak memory at most 1,000 MB, download at most 600 MB.

- [ ] **Step 5: Recommend one**

  The smallest passing model. If none passes, list the misses by topic and language, and say whether the topic descriptions or the model look at fault.

- [ ] **Step 6: Commit** `spike: compare multilingual embedding models`

---

### Task 3: Vector scan

**Question:** Is a plain scan over 100,000 vectors fast enough without a vector extension?

**Files:**
- Create: `spikes/scan/{Cargo.toml,src/main.rs}`

**Interfaces:**
- Produces: timings for each dimension and format.

- [ ] **Step 1: Write the program**

  With a fixed seed, fill a SQLite file (WAL mode) with 100,000 normalized random vectors in `embedding(article_id INTEGER PRIMARY KEY, vec BLOB)`, for each combination of 384 and 768 dimensions, `f32` and `i8`. Then time the top 20 by dot product, two ways:
  - `from_db`: read rows from SQLite for every query.
  - `in_memory`: load once into one flat array, then scan it on a single thread.

  50 queries each. Print p50 and p95, load time, memory for the array, file size, and the top-20 overlap of `i8` with `f32`. Reopen the file and time the first query separately as `first_query`.

- [ ] **Step 2: Run it**

  Run: `cargo run --release`. Pass: at 384 dimensions, one of the two ways has p95 at most 100 ms, and `first_query` is at most 1 second. Random vectors are the worst case for `i8` overlap, so report that number without a threshold.

- [ ] **Step 3: Commit** `spike: time vector scans over 100k articles`

---

### Task 4: Article extraction

**Question:** Does `dom_smoothie` extract real articles well, and does our block list cover what comes out?

**Files:**
- Create: `spikes/extract/{Cargo.toml,urls.txt,src/main.rs}`

**Interfaces:**
- Produces: a score for each page, and a count of HTML elements our block list does not cover.

- [ ] **Step 1: Pick 50 URLs before writing any code**

  Real articles from at least 40 sites: 20 personal developer blogs, 10 company engineering blogs, 8 news sites, 6 in Spanish and 6 in Portuguese. At least 15 with code blocks and 5 with tables. No Substack, because its terms ban scraping. Leave out any page whose `robots.txt` disallows it.

- [ ] **Step 2: Write the program**

  Fetch each page once, 8 at a time and never two at once from the same site, with a 20-second timeout and a generic user agent. Store it in `cache/`, and read from there on later runs. Run `Readability::extract()`, and for each page write the title, the text, and counts of `pre`, `table` and `img` before and after extraction to `cache/out/<n>.txt`. Print a total count of extracted element names outside this list: `p h1-h6 ul ol li blockquote pre code img figure figcaption table thead tbody tr th td hr video audio strong b em i a br sub sup div span section article`.

- [ ] **Step 3: Score every page by comparing the output with the original**

  - **Good:** all of the article, no junk.
  - **Usable:** small losses or a little junk.
  - **Bad:** missing paragraphs, missing code or tables, or the wrong content.

  Pass: at least 80% good, at most 10% bad. Failed fetches are listed separately and not scored; replace them until 50 are scored.

- [ ] **Step 4: Explain the failures**

  Group usable and bad pages by cause. Propose additions to the block list only for elements that carry meaning and appear on 3 or more pages.

- [ ] **Step 5: Commit** `spike: score article extraction on real pages` (URLs and scores only, no page content)

---

### Task 5: Results

**Files:**
- Create: `docs/research/2026-12-27-phase-0-results.md` (on `docs/v1-design`)
- Modify: `docs/roadmap.md`, and the design if a result changes it

**Interfaces:**
- Consumes: the results of Tasks 1 to 4.
- Produces: the facts the phase 1 plan is built on.

- [ ] **Step 1: Write the results**

  For each question: the answer in one sentence, the numbers against their thresholds, what surprised us, and what it means for phase 1 or 2. Include the machine (Apple M4, 24 GB, macOS 26.5.2), crate versions and the spike branch's commit.

- [ ] **Step 2: Bring changes to the owner**

  List every missed threshold and every design change it suggests. Edit the design only after the owner agrees, then add a row to `docs/decisions.md`.

- [ ] **Step 3: Update the roadmap**

  Tick the four phase 0 items and point **Now** at the phase 1 plan.

- [ ] **Step 4: Commit** `docs: record phase 0 results` on `docs/v1-design`. Leave `spike/phase-0` unmerged.
