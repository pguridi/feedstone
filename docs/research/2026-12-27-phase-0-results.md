# Phase 0 results

Tested on 2026-12-27 on an Apple M4, 24 GB, macOS 26.5.2. Code: branch `spike/phase-0` at `b1427fd`, never merged. Pass marks were set in [the plan](../superpowers/plans/2026-12-27-phase-0-throwaway-tests.md) before testing. A fresh reviewer checked the work, and this version includes their corrections.

| Test | Result |
|---|---|
| YouTube inline | **Pass so far**: plays, and the frame could not call the app. The sandboxed frame works too. Some fullscreen cases are unconfirmed |
| Vector scan | **Pass**, by a wide margin |
| Article extraction | **Missed**: 58% good against 80%, and much worse in Spanish and Portuguese. Bad pages within the limit (8% against 10%) |
| Embedding model | **Missed**: no model met every mark |

## YouTube: inline works

Tauri 2.13.1, packaged app. The frame loads a loopback page that holds YouTube's player.

- The owner checked the packaged app and reported that it works fine. They then confirmed that the sandboxed frame works. Leaving fullscreen with Esc, and starting with the app already fullscreen, were not confirmed individually.
- The page inside the frame tried to call the app in three ways. Tauri's objects were not present in it, and every hand-made message was rejected for lacking the app's key. The app logged no call from the frame.
- The server answered only the valid request. Bad IDs, other paths and a wrong Host header all got an empty 404.
- **Limit of this test:** every message used a wrong key, so Tauri refused it before checking permissions. It shows that a frame without the key is refused, not that permissions alone would stop one that had it.
- **Not tested:** a frame trying to navigate the main window, and the fallback window.

**Means:** build it as designed. The sandboxed frame is **required**, because it also stops the frame from navigating the main window. In phase 1, add tests for that, and for permissions with a valid key.

## Vector scan: no extension needed

100,000 random vectors, top 20, one thread, 50 queries each. `rusqlite` 0.44.

| Vectors | From SQLite, p95 | In memory, p95 | First query, not cached | File |
|---|---|---|---|---|
| 384, f32 | 40 ms | 3.1 ms | 124-141 ms | 195 MB |
| 384, i8 | 10 ms | 0.8 ms | 25-46 ms | 39 MB |
| 768, f32 | 77 ms | 6.3 ms | 228-264 ms | 391 MB |
| 768, i8 | 25 ms | 1.5 ms | 49-57 ms | 78 MB |

The limits were 100 ms at p95 and 1 second for the first query. Storing i8 kept 99% of the same top 20.

**These random vectors flatter i8.** On real MiniLM vectors, the scale used here cut off 4.7% of values, and the top-20 overlap fell to 96% among only 108 items. Topic accuracy did not suffer.

**Means:** 384-dimension vectors can be scanned straight from SQLite, even as f32. i8 is likely fine, but choose its scale from real vectors and measure again first. sqlite-vector stays unnecessary at this size.

## Extraction: good text, some real losses

`dom_smoothie` 0.20 on 50 pages, scored by an AI agent and then partly rescored by the reviewer, who moved five pages from good to usable.

| Pages | Good | Usable | Bad |
|---|---|---|---|
| English (38) | 27 (71%) | 7 | 4 |
| Spanish and Portuguese (12) | 2 (17%) | 10 | 0 |
| All (50) | 29 (58%) | 17 (34%) | 4 (8%) |

The Spanish and Portuguese pages were all news sites and blogs with heavier page furniture, while many English ones were plain developer blogs. So this may reflect the kind of site more than the language. Either way, it is what a reader in those languages would see.

- **Bad:** lists and quotes dropped (danluu.com), paragraphs dropped (fasterthanli.me), side notes and code playgrounds dropped (joshwcomeau.com), formulas dropped (eli.thegreenplace.net).
- **Usable:** mostly junk around or inside the text, such as related links, promotions, "continues after the ad", tables of contents, author bios or a comment form. Several lost the key-points list or introduction above the article. The rest lost diagrams, interactive graphics or photos.
- **Kept:** almost every code block and every article table. Only 12 of the scored pages had code, not the planned 15, so three unscored extras were checked too.
- **Three sites served no article:** two refused with an error, and one returned a bot check as a normal page. One old link was a redirect page.
- **Block list:** `details` with `summary` and underlined text (`u`) appear on 4 or more pages and carry meaning. `svg` appears on 5 but is blocked for safety. The converter must also read `picture` and `source` to find images.
- **Not tested:** turning the extracted page into our blocks.

**Proposed for phase 1**
1. Add our own step around the extractor: put back dropped lists, quotes and paragraphs that sit between kept ones, and remove known junk, with rules for Spanish and Portuguese as well as English.
2. Compare the page with the feed's own text, and keep whichever is more complete.
3. Detect bot checks and redirect pages, and fall back to the excerpt.
4. Add a collapsible-section block. Treat underline as plain text.
5. Keep formulas at least as text, using the fallback text inside them.
6. Keep these 50 pages as a local test set, with more Spanish and Portuguese ones, and report each language separately. The target stays 80% good in each. Nothing yet shows that this is reachable.

## Embeddings: useful, but not as a single label

`fastembed` 8.1.2. 36 invented articles, each in three languages, matched against 12 one-sentence English topic descriptions.

| Model | English | Spanish | Portuguese | Right topic in top 3 | Speed | Peak memory | Download |
|---|---|---|---|---|---|---|---|
| Target | 75% | 75% | 75% | - | 20/s | 1,000 MB | 600 MB |
| MiniLM (paraphrase, 384) | 81% | 72% | 69% | 92-97% | 214/s | 796 MB | 258 MB |
| E5 small (384) | 67% | 72% | 64% | 83-89% | 101/s | 3,911 MB | 482 MB |
| E5 base (768) | 86% | 75% | 75% | 97-100% | 48/s | 6,160 MB | 1,090 MB |

- MiniLM is a compressed (half-precision) build and the E5 models are not, so their memory use is not a like-for-like comparison.
- E5 base reached 75% everywhere, but it failed on memory and download, and its gap to English is just over the 10-point limit. MiniLM's gap in Portuguese is too.
- All three matched every translated article to its English original.
- One article is worth 2.8 points, so MiniLM missed by one article in Spanish and two in Portuguese. The set is small, invented by us, and deliberately avoids naming the topic in many articles.
- **A few topics attract everything.** 17 of MiniLM's 28 misses went to databases or hardware, and 23 of 35 for E5 small went to databases. That points to the topic descriptions or how scores are compared.
- **Matching by example was weak:** comparing articles with two others on the same topic gave MiniLM only 39-44%. Two examples is very few, but ranking by "similar to what you liked" relies on this, so it needs its own test.
- **Speed and memory depend on text length.** With long texts, MiniLM managed 15 per second and used 1,844 MB, missing both limits.

**Proposed for phase 2**
1. Start from MiniLM, embedding only the title and excerpt, cut to 128 tokens, in small batches.
2. Even out the scores between topics, so a few do not attract everything.
3. Without an API key, let an article match more than one topic only above a measured confidence level. How many, and at what level, is not known yet. With a key, AI labels decide.
4. Test "similar to what you liked" with realistic numbers of liked articles.
5. Load the model only while there is work, because of its memory use.
6. Measure all of this on real articles, separate from the ones used for tuning.

## Open

- YouTube Premium: decided. The player stays signed out in v1, with "Open in YouTube" on every video.
- None of the proposals above are in the design yet. They need the owner's agreement.
