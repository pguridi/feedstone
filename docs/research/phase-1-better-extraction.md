# Better extraction, and a signal for paywalled pages: results

Measured on 2026-12-28 with `cargo run --release -p feedstone-core --example score`.

**Result: better everywhere, but the 80% mark is only reached on the old pages.** On 48 new pages from sites that are not in the set, good pages went from 15 (31%) to 27 (56%). On the old sets, 41 of 50 tuning pages (82%) and 20 of 24 holdout pages (83%) are good. The new pages are the honest number: the old sets are kinder than the web is.

## How it was measured

- **Old sets:** the 74 pages and quotes of `phase-1a-extraction.md`. The holdout was measured once, at the end, and once more after the fix below. Nobody looked at its failures.
- **New pages:** the sites were listed before anything was fetched, and the page is the newest entry of each feed. Each was fetched once, on 2026-12-27 or 28. Many sites refused, and were replaced from a second list, not asked again. 48 pages count: 15 English, 15 Spanish, 17 Portuguese, and one that turned out to be Italian.
- **Quotes:** three agents wrote them from the pages alone, without knowing the rules, in the same way as before: 3 to 6 that must be there, 2 to 4 that must not.
- **The rules were made with other pages:** the tuning set, 29 pages from other new sites, and 25 pages of sites that often have a paywall. One page is in both.
- The new pages are not in the repository, and neither are their quotes.

## Good pages

| Set | Before | **After** | Text missing | Junk left in |
|---|---|---|---|---|
| Tuning, all (50) | 35 (70%) | **41 (82%)** | 1 → 1 | 14 → 8 |
| Tuning, English (38) | 27 (71%) | **30 (78%)** | 1 → 1 | 10 → 7 |
| Tuning, Spanish (6) | 4 (66%) | **6 (100%)** | 0 → 0 | 2 → 0 |
| Tuning, Portuguese (6) | 4 (66%) | **5 (83%)** | 0 → 0 | 2 → 1 |
| **Holdout, all (24)** | 17 (70%) | **20 (83%)** | 1 → 1 | 6 → 3 |
| Holdout, Spanish (12) | 8 (66%) | **10 (83%)** | 0 → 0 | 4 → 2 |
| Holdout, Portuguese (12) | 9 (75%) | **10 (83%)** | 1 → 1 | 2 → 1 |
| **New, all (48)** | 15 (31%) | **27 (56%)** | 16 → 5 | 28 → 17 |
| New, English (15) | 5 (33%) | **8 (53%)** | 4 → 1 | 10 → 6 |
| New, Spanish (15) | 4 (26%) | **8 (53%)** | 8 → 2 | 7 → 5 |
| New, Portuguese (17) | 5 (29%) | **10 (58%)** | 4 → 2 | 11 → 6 |
| New, Italian (1) | 1 | **1** | 0 → 0 | 0 → 0 |

Percentages are rounded down. All sets keep the same code blocks and tables.

**One fix came after the first look at these numbers.** The first run on the new pages gave the same 27 good pages, but one real introduction was lost that the old rules had. It stood in a box called `newsletter-page-intro`. That page was opened and the rule was corrected, for every site. "Text missing" on the new pages was 6 before the fix. A second page was opened too, `abc.es`, see below. Strictly, these two pages no longer count as unseen.

## What changed in the text

- **Boxes around the text**, found by structure: nearly all letters are links to other pages of the site; links to places on the same page (tables of contents); links with `rel=tag` or for sharing; a field for an address; rows of equal cards after the text; a start with the name of the author, late on the page. Each rule has a limit on how much text it may remove.
- **Names of classes** such as `newsletter` count only for a small box, after real text, that also has a link or a button or says very little.
- **Lines that only lead to another article**, such as "Read also: …", if the rest of the line is a link to the same site.
- **The first and last lines:** a repeated title, a line that is a date, the name of the author, a heading with nothing below it, a paragraph that was already there.
- **Introductions** may be a heading, or stand above the title if they are the description that the page gives of itself.

## What got worse

- No page of the 122 that was good before is bad now, and no quote that was found before is lost.
- One piece of junk is new on the new pages.
- There are fewer images: 192 to 184 on the tuning pages, 69 to 59 on the holdout and 108 to 97 on the new pages. All that were lost on the tuning and development pages were checked: photos of authors, logos, adverts and thumbnails of other articles. Those on the holdout and the new pages were not looked at.
- Pages take longer, because each is read once more. The slowest tuning page took under 0.2 seconds in a release build.

Cloudflare: 8 pages and their feed were fetched once. Every line of the feed is on every page, and the text is the same as before, byte for byte.

## Paywalled pages

A page is marked only if something is missing **and** the page says why:

- it says that it is not free (`isAccessibleForFree` in JSON-LD), and shows almost no text, or far less than the number of words it gives, or hides the part that it names as locked;
- or it shows a known sentence such as "Subscribe to continue reading", and is very short or ends in "…".

Saying "not free" alone is not enough: 19 of the pages here say so and send the whole text. The hidden part is only counted, never shown.

| Pages | Cut | Marked | Complete, but marked |
|---|---|---|---|
| Used for making the rule (53) | 6 | 3 | **0** |
| Old sets (74) | none known | 0 | **0** |
| New (49) | 2 | 1 | **0** |

- The new page that is marked is `abc.es`. It was noted as free, because its hidden text had been read from the source. The page shows a teaser and hides the rest, so the mark is right. Its quotes were not changed, so it still counts as a bad page.
- **Missed:** `elespectador.com` and `haaretz.com`, because other text on the page hides how short the article is, and `elnorte.com` and `reforma.com`, which show one paragraph and no notice.

## What is still wrong

From the tuning pages, all junk but the first:

- `joshwcomeau.com`: a real paragraph in an `aside` is lost by the library.
- `fasterthanli.me`, `scattered-thoughts.net`: "this animation requires javascript".
- `dropbox.tech`, `slack.engineering`: "come work with us" as an ordinary last paragraph.
- `eli.thegreenplace.net`: "For comments, please send me an email". A rule for it was made and dropped, because "Send your photos to …" would go too.
- `bleepingcomputer.com`, `canaltech.com.br`, `theverge.com`: a promotion that is written like any paragraph, with nothing in the structure that tells it apart.

## Why it stops here

What is left is mostly text that only its meaning shows to be junk. More phrases or names of classes would raise the number on these pages and not on the next ones, as in phase 1a. Two things could help:

1. **Compare several pages of one site.** A block that is the same on many of them is not the article. This needs earlier pages of the feed at hand, and extraction sees one page at a time. It fits once original pages are kept.
2. **More pages to measure with.** These 48 are now seen as totals, and two of them opened.

## Not checked

- Which new pages fail, and why. Nobody looked, so that they can be used again.
- Pages for people who are signed in, and pages that a script fills.
- Class names that a style sheet hides. Style sheets are still not read.
- The message in the reader was tested in the UI tests, not looked at in the app.
- `dom_smoothie` alone takes about 3 seconds on 2 MB of signs without letters inside 200 nested boxes, in a release build. That is not new, and no limit covers it.
