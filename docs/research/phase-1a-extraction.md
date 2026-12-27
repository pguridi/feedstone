# Choosing the article text: results

Measured on 2026-12-27 with `cargo run --release -p feedstone-core --example score`.

**Result: `trafilatura` is out, and extraction still misses the 80% mark.** With both libraries, 18 of 24 new pages were good, against 17 with `dom_smoothie` alone. That is 4 points better, and the plan asked for 10.

The rules changed after a review, to never show hidden text and to avoid deleting real sentences. **With the final rules, 35 of 50 tuning pages (70%) and 17 of 24 new pages (70%) are good.**

## How it was measured

- 74 saved pages: the 50 from phase 0, and 24 new ones in Spanish and Portuguese. The new ones are the holdout set: they only measure, and no rule was tuned on them.
- For each page, 3 to 6 quotes that must be in the text (always the first and last paragraph) and 2 to 4 that must not. They were written by reading the pages, before any extractor ran.
- A page is good when every quote is right. One piece of junk is enough to fail, so this is stricter than the "good" of phase 0, and the two numbers cannot be compared.
- Links and quotes are in `crates/core/tests/extraction/expectations.toml`. The pages stay in the git-ignored `testset/`.

## Good pages

| Set | `dom_smoothie` alone | Both libraries, voting | First rules | **Final rules** |
|---|---|---|---|---|
| Tuning, all (50) | 33 (66%) | 44 (88%) | 40 (80%) | **35 (70%)** |
| Tuning, English (38) | 26 (68%) | 33 (86%) | 29 (76%) | **27 (71%)** |
| Tuning, Spanish (6) | 3 (50%) | 6 (100%) | 6 (100%) | **4 (66%)** |
| Tuning, Portuguese (6) | 4 (66%) | 5 (83%) | 5 (83%) | **4 (66%)** |
| **Holdout, all (24)** | 17 (70%) | 18 (75%) | 16 (66%) | **17 (70%)** |
| Holdout, Spanish (12) | 9 (75%) | 8 (66%) | 7 (58%) | **8 (66%)** |
| Holdout, Portuguese (12) | 8 (66%) | 10 (83%) | 9 (75%) | **9 (75%)** |

Percentages are rounded down. Both sets of rules are `dom_smoothie` and then our own. All four kept the same 201 code blocks. The holdout pages have no code or tables. There is no English holdout set.

| Pages with a problem | `dom_smoothie` alone | First rules | **Final rules** |
|---|---|---|---|
| Tuning: text missing / junk left in | 5 / 14 | 1 / 9 | **1 / 14** |
| Holdout: text missing / junk left in | 2 / 5 | 1 / 7 | **1 / 6** |

## What this means

- **The first rules had partly learned the tuning pages by heart.** Several junk phrases came from those very pages. The final rules leave them out: 5 fewer tuning pages are good, and 1 more holdout page.
- **Our rules save text more than they make pages good.** Pages with missing text went from 7 to 2 of 74, but good holdout pages stay at 17. On 19 fresh pages from other sites, chosen by the reviewer, the rules put back a real introduction on 7. They still add junk on one of them (Folha).
- **One holdout page is 4 points.** The four holdout results are between 16 and 18 of 24, too close to rank with confidence. The decision follows the rule set before measuring.
- **Most failures are junk, not lost text.** Author bios, promotions and related links look like paragraphs to the library.

## The final rules

- **Introduction:** new paragraphs and lists longer than 40 letters between the title and the text, unless they are mostly links. They keep their place on the page. The title is the last `h1`, or an `h2` that repeats the `<title>` of the page with or without the name of the site.
- **Hidden text is never an introduction:** `hidden`, `display:none`, `visibility:hidden`, `aria-hidden="true"` and closed dialogs, with everything inside. Style sheets are not read, so text hidden by a class can still get in.
- **Photo credits:** a paragraph right after an image is left out when it has a clear credit, such as "Foto: " or "/Shutterstock". A caption without one looks like any paragraph, so it stays.
- **Junk phrases** must be the whole paragraph, and none comes from a single site.
- **Notices** of a bot check, a block or a redirect count only on a page with less than 300 letters in all, so longer block pages are missed.

## What was tried and dropped

- **Voting** between the libraries, with single votes kept only between agreed blocks. The plan also limited this to the closest shared container, but anything between two blocks in reading order is always inside it, so that condition did nothing.
- `trafilatura` also took 24 seconds in a test build on a small page of 20,000 equal paragraphs, in a run where `dom_smoothie` alone passed the same test. It was not profiled.
- **Keeping everything between kept blocks**, with one library. It nearly doubled the images on the holdout pages (69 to 129) and gained no good page.

## Limits

- Two `drop` quotes were wrong and were replaced after the first baseline, because the articles contained them too: "Documentation" (blog.rust-lang.org) and a headline on microsiervos.com. This moved the tuning baseline from 31 to 33.
- The holdout totals were seen several times while the rules were being written, but never which pages failed or why.
- All pages come from one day, and mostly from news sites and blogs.

## Open

1. The 80% mark is missed in every language: English 71% (tuning), and on new pages Spanish 66% and Portuguese 75%. Most failures are junk. This is on the roadmap.
2. An introduction written as a heading is not put back, and a paywalled page gives no signal. Both are on the roadmap.
3. The holdout pages can be used once more only if nobody studies their failures. Work on those failures needs new pages to measure with.
