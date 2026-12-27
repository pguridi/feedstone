# Choosing the article text: results

Measured on 2026-12-27 with `cargo run --release -p feedstone-core --example score`.

**Result: `trafilatura` is out, and extraction still misses the 80% mark on new pages.** With both libraries, 18 of 24 new pages were good, against 17 with `dom_smoothie` alone. That is 4 points better, and the plan asked for 10.

## How it was measured

- 74 saved pages: the 50 from phase 0, and 24 new ones in Spanish and Portuguese. The new ones are the holdout set: they only measure, and no rule was tuned on them.
- For each page, 3 to 6 quotes that must be in the text (always the first and last paragraph) and 2 to 4 that must not. They were written by reading the pages, before any extractor ran.
- A page is good when every quote is right. One piece of junk is enough to fail, so this is stricter than the "good" of phase 0, and the two numbers cannot be compared.
- Links and quotes are in `crates/core/tests/extraction/expectations.toml`. The pages stay in the git-ignored `testset/`.

## Good pages

| Set | `dom_smoothie` alone | Both libraries, voting | **Chosen:** `dom_smoothie` and our rules |
|---|---|---|---|
| Tuning, all (50) | 33 (66%) | 44 (88%) | **40 (80%)** |
| Tuning, English (38) | 26 (68%) | 33 (86%) | **29 (76%)** |
| Tuning, Spanish (6) | 3 (50%) | 6 (100%) | **6 (100%)** |
| Tuning, Portuguese (6) | 4 (66%) | 5 (83%) | **5 (83%)** |
| **Holdout, all (24)** | 17 (70%) | 18 (75%) | **16 (66%)** |
| Holdout, Spanish (12) | 9 (75%) | 8 (66%) | **7 (58%)** |
| Holdout, Portuguese (12) | 8 (66%) | 10 (83%) | **9 (75%)** |

Percentages are rounded down. All three kept the same 201 code blocks. The holdout pages have no code or tables. There is no English holdout set.

| Pages with a problem | `dom_smoothie` alone | Chosen |
|---|---|---|
| Tuning: text missing / junk left in | 5 / 14 | 1 / 9 |
| Holdout: text missing / junk left in | 2 / 5 | 1 / 7 |

## What this means

- **Our rules do not help on new pages.** They gained 7 tuning pages and lost 1 holdout page. The step that puts back the introduction recovers lost text, but it also lets in whatever else a site puts between the title and the text.
- **The gains on the tuning pages are partly learned by heart.** Several junk phrases come from those very pages.
- **One holdout page is 4 points.** The three holdout results are 16, 17 and 18 of 24, too close to rank with confidence. The decision follows the rule set before measuring.
- **Most failures are junk, not lost text.** Author bios, promotions and related links look like paragraphs to the library.

## What was tried and dropped

- **Voting** between the libraries, with single votes kept only between agreed blocks. The plan also limited this to the closest shared container, but anything between two blocks in reading order is always inside it, so that condition did nothing.
- `trafilatura` also took 24 seconds in a test build on a small page of 20,000 equal paragraphs, in a run where `dom_smoothie` alone passed the same test. It was not profiled.
- **Keeping everything between kept blocks**, with one library. It nearly doubled the images on the holdout pages (69 to 129) and gained no good page.

## Limits

- Two `drop` quotes were wrong and were replaced after the first baseline, because the articles contained them too: "Documentation" (blog.rust-lang.org) and a headline on microsiervos.com. This moved the tuning baseline from 31 to 33.
- The holdout totals were seen several times while the rules were being written, but never which pages failed or why.
- All pages come from one day, and mostly from news sites and blogs.

## Open

1. The 80% mark is missed in English (76%, tuning), and on new pages in Spanish (58%) and Portuguese (75%).
2. The introduction step should be judged again on fresh pages. Leaving it out would be a small change.
3. The holdout pages can be used once more only if nobody studies their failures. Work on those failures needs new pages to measure with.
