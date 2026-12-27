# Phase 0 results

Tested on 2026-12-27 on an Apple M4, 24 GB, macOS 26.5.2. Code: branch `spike/phase-0` at `b1427fd`, never merged. Pass marks were set in [the plan](../superpowers/plans/2026-12-27-phase-0-throwaway-tests.md) before testing.

| Test | Result |
|---|---|
| YouTube inline | **Pass** |
| Vector scan | **Pass**, by a wide margin |
| Article extraction | **Missed**: 68% good against 80%. Bad pages within the limit (8% against 10%) |
| Embedding model | **Missed**: no model met every mark |

## YouTube: inline works

Tauri 2.13.1, packaged app. The frame loads a loopback page that holds YouTube's player.

- The owner checked the packaged app and reported that it works fine. Individual checks were not reported separately, including the stricter sandboxed frame.
- The page inside the frame tried to call the app in three ways. Tauri's objects were not present in it, and every hand-made message was rejected for lacking the app's key. The app logged no call from the frame.
- The server answered only the valid request. Bad IDs, other paths and a wrong Host header all got an empty 404.
- **Not tested:** the fallback window, since nothing failed.

**Means:** build it as designed. Prefer the sandboxed frame if it passes the same checks.

## Vector scan: no extension needed

100,000 random vectors, top 20, one thread, 50 queries each. `rusqlite` 0.44.

| Vectors | From SQLite, p95 | In memory, p95 | First query, not cached | File |
|---|---|---|---|---|
| 384, f32 | 40 ms | 3.1 ms | 124-141 ms | 195 MB |
| 384, i8 | 10 ms | 0.8 ms | 25-46 ms | 39 MB |
| 768, f32 | 77 ms | 6.3 ms | 228-264 ms | 391 MB |
| 768, i8 | 25 ms | 1.5 ms | 49-57 ms | 78 MB |

The limits were 100 ms at p95 and 1 second for the first query. Storing i8 kept 99% of the same top 20.

**Means:** store 384-dimension i8 vectors and scan them straight from SQLite. sqlite-vector stays unnecessary at this size.

## Extraction: good text, some real losses

`dom_smoothie` 0.20 on 50 pages: 34 good, 12 usable, 4 bad. Scored by one reader (the AI agent), by comparing the output with paragraphs, code, tables and images in the source.

- **Bad:** lists and quotes dropped (danluu.com), paragraphs dropped (fasterthanli.me), side notes and code playgrounds dropped (joshwcomeau.com), formulas dropped (eli.thegreenplace.net).
- **Usable:** seven had junk at the start or end, such as related posts, promotions, author bios or a comment form. Two lost the key-points list above the article. The rest lost diagrams, interactive graphics or photos.
- **Kept:** almost every code block and every article table. Only 12 of the scored pages had code, not the planned 15, so three unscored extras were checked too.
- **Three sites served no article:** two refused with an error, and one returned a bot check as a normal page. One old link was a redirect page.
- **Block list:** `details` with `summary` and underlined text (`u`) appear on 4 or more pages and carry meaning. `svg` appears on 5 but is blocked for safety.

**Proposed for phase 1**
1. Add our own step around the extractor: put back dropped lists, quotes and paragraphs that sit between kept ones, and trim known junk at the ends.
2. Compare the page with the feed's own text, and keep whichever is more complete.
3. Detect bot checks and redirect pages, and fall back to the excerpt.
4. Add a collapsible-section block. Treat underline as plain text.
5. Keep these 50 pages as a local test set. The target stays 80% good.

## Embeddings: useful, but not as a single label

`fastembed` 8.1.2. 36 invented articles, each in three languages, matched against 12 one-sentence English topic descriptions.

| Model | English | Spanish | Portuguese | Right topic in top 3 | Speed | Peak memory | Download |
|---|---|---|---|---|---|---|---|
| Target | 75% | 75% | 75% | - | 20/s | 1,000 MB | 600 MB |
| MiniLM (paraphrase, 384) | 81% | 72% | 69% | 92-97% | 214/s | 796 MB | 258 MB |
| E5 small (384) | 67% | 72% | 64% | 83-89% | 101/s | 3,911 MB | 482 MB |
| E5 base (768) | 86% | 75% | 75% | 97-100% | 48/s | 6,160 MB | 1,090 MB |

- E5 base reached 75% everywhere, but it failed on memory and download, and its gap to English is just over the 10-point limit.
- All three matched every translated article to its English original.
- One article is worth 2.8 points, so MiniLM missed by one article in Spanish and two in Portuguese. The set is small, invented by us, and deliberately avoids naming the topic in many articles.
- Most misses are between neighbouring topics, such as devops and security.

**Proposed for phase 2**
1. Use MiniLM.
2. Without an API key, treat topics as scores: an article can match up to three, instead of being forced into one. With a key, AI labels decide.
3. Load the model only while there is work, because of its memory use.
4. Measure again with real articles before relying on it.

## Open

- YouTube Premium: the player is signed out, so Premium users may see ads. Under discussion with the owner.
- None of the proposals above are in the design yet. They need the owner's agreement.
