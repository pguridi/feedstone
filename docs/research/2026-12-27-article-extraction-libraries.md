# Libraries for clean article text

Researched and tested on 2026-12-27, on the 50 saved pages from phase 0. Code: `spikes/compare` on branch `spike/phase-0` at `283f762`.

## Options in Rust

| Crate | What it is | Licence | Notes |
|---|---|---|---|
| `dom_smoothie` 0.20 | Port of Mozilla Readability | MIT | What phase 0 used |
| `legible` 0.5.1 | Another Readability port | Apache-2.0 | Same scores as dom_smoothie here. Its README describes a newer, unpublished version, not tested |
| `trafilatura` 0.6.1 | Port of Trafilatura, through its Go version | Apache-2.0 | Young: created February 2026, 10 stars |
| `rs-trafilatura` 0.2.2 | Another Trafilatura port, plus page-type detection | MIT or Apache-2.0 | Last push April 2026 |
| `readability-rust` 0.1 | Port of Mozilla Readability | Apache-2.0 | Not tested. Last push November 2025 |
| `article_scraper` 4.0 | Readability plus site rules | GPL-3.0 | Ruled out by licence |
| `htmd` 0.8 | HTML to Markdown | Apache-2.0 | Converts, but does not find the article |

Not Rust, but useful:
- **[ftr-site-config](https://github.com/fivefilters/ftr-site-config):** about 2,000 hand-written rules for specific sites, in the public domain (CC0), still updated. It has rules for 15 of our 50 pages. We have not tested whether they still work.
- **[Defuddle](https://github.com/kepano/defuddle):** the JavaScript extractor behind Obsidian Web Clipper, MIT. It gives formulas, footnotes and code a consistent form. A source of ideas.
- **Chrome:** [its documentation](https://chromium.googlesource.com/chromium/src/+/4b55a94de2b88d079652b5bc369868ccea532957/docs/accessibility/browser/reader_mode.md) describes desktop reader mode as built on DOM Distiller, and its source also has a modified Readability. We did not confirm what current versions use.

Published benchmarks mostly place Trafilatura above Readability. [WCXB](https://arxiv.org/abs/2605.21097) gives 0.79 against 0.67 across page types, with `rs-trafilatura` first at 0.86. Its author also wrote `rs-trafilatura`, so it is not independent.

## Our test

10 passages that must be kept, and 14 pieces of junk that must go. They were picked mostly from dom_smoothie's known mistakes, so they are unfair to it. They show what the others fix, not which is best overall.

| Library | Lost text recovered | Junk absent | Time per page |
|---|---|---|---|
| dom_smoothie, legible | 0 of 10 | 3 of 14 | 2 ms |
| trafilatura | 3 of 10 | 10 of 14 | 12 ms |
| rs-trafilatura | 2 of 10 | 7 of 14 | 13 ms |

Of the text pieces kept by at least three of the four libraries, trafilatura kept 99.7% in English and 98.1% in Spanish and Portuguese. Two of the four are Readability ports, so this measure leans their way.

**Neither can simply replace dom_smoothie, because the reader needs structure:**

| Found across 50 pages | dom_smoothie | trafilatura | rs-trafilatura |
|---|---|---|---|
| `pre` code blocks | 201 | 27 | 201 |
| ...with line breaks inside | 189 | 27 | 128 |
| Images | 192 | 115 | 0 |
| Tables | 27 | 23 | 23 |

Images and links were switched on for both Trafilatura ports. trafilatura may be turning some code blocks into plain `code`; we did not check.

None recovered the lost introductions and key points in the five Spanish and Portuguese pages checked, nor the formula or the border-radius passage.

## Proposal

**Use two libraries to choose the text, and build our blocks from the original page.**

1. dom_smoothie and trafilatura each say which text belongs to the article.
2. Our converter walks the original page and makes blocks from what they chose, so code, images and tables stay intact.
3. Where they disagree, simple rules decide. For example, keep text between kept pieces, and drop it at the edges.
4. Our own rules cover what both miss: introductions above the article, formulas, and known junk phrases in each language.
5. Site rules in the ftr-site-config format can come later, for sites that still fail.

This has not been built or measured. Phase 1 should start by trying it on these 50 pages, plus new ones it was not tuned on. If the second library does not earn its place, drop it.

**Licence question:** these libraries use Mozilla's CSS crates (`cssparser`, `selectors`), which are MPL-2.0. The Tauri test app includes `cssparser` too. MPL asks for changes to those files to be shared and does not extend to the rest of the app. Our "permissive only" rule does not mention it, so the owner needs to decide.
