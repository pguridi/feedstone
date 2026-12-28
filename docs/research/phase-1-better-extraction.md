# Better extraction, and a signal for paywalled pages: results

Measured on 2026-12-28 with `cargo run --release -p feedstone-core --example score`.

**Result: compared with the old rules, no real text is lost on the 423 pages whose changes were read, but there are fewer good pages than the first version had.** On 48 new pages from sites that are not in the set, good pages went from 15 (31%) to 20 (41%). On the old sets, 38 of 50 tuning pages (76%) and 17 of 24 holdout pages (70%) are good. The 80% mark is not reached.

This is the second version. The first one had 27 (56%), 41 (82%) and 20 (83%), but a review with 247 other pages found that it lost real text on 10 of them, among it all the ingredients of a recipe and two whole reviews. The rules were made narrower or dropped, because losing nothing real matters more than the number of good pages.

## How it was measured

- **Old sets:** the 74 pages and quotes of `phase-1a-extraction.md`. The holdout was measured once, at the end, and once more after the fix below. Nobody looked at its failures.
- **New pages:** the sites were listed before anything was fetched, and the page is the newest entry of each feed. Each was fetched once, on 2026-12-27 or 28. Many sites refused, and were replaced from a second list, not asked again. 48 pages count: 15 English, 15 Spanish, 17 Portuguese, and one that turned out to be Italian.
- **Quotes:** three agents wrote them from the pages alone, without knowing the rules, in the same way as before: 3 to 6 that must be there, 2 to 4 that must not.
- **The rules were made with other pages:** the tuning set, 29 pages from other new sites, and 25 pages of sites that often have a paywall. One page is in both.
- The new pages are not in the repository, and neither are their quotes.

## Good pages

| Set | Before | First version | **Now** | Text missing | Junk left in |
|---|---|---|---|---|---|
| Tuning, all (50) | 35 (70%) | 41 (82%) | **38 (76%)** | 1 → 1 | 14 → 11 |
| Tuning, English (38) | 27 (71%) | 30 (78%) | **28 (73%)** | 1 → 1 | 10 → 9 |
| Tuning, Spanish (6) | 4 (66%) | 6 (100%) | **5 (83%)** | 0 → 0 | 2 → 1 |
| Tuning, Portuguese (6) | 4 (66%) | 5 (83%) | **5 (83%)** | 0 → 0 | 2 → 1 |
| **Holdout, all (24)** | 17 (70%) | 20 (83%) | **17 (70%)** | 1 → 1 | 6 → 6 |
| Holdout, Spanish (12) | 8 (66%) | 10 (83%) | **8 (66%)** | 0 → 0 | 4 → 4 |
| Holdout, Portuguese (12) | 9 (75%) | 10 (83%) | **9 (75%)** | 1 → 1 | 2 → 2 |
| **New, all (48)** | 15 (31%) | 27 (56%) | **20 (41%)** | 16 → 5 | 28 → 25 |
| New, English (15) | 5 (33%) | 8 (53%) | **5 (33%)** | 4 → 1 | 10 → 10 |
| New, Spanish (15) | 4 (26%) | 8 (53%) | **7 (46%)** | 8 → 2 | 7 → 6 |
| New, Portuguese (17) | 5 (29%) | 10 (58%) | **7 (41%)** | 4 → 2 | 11 → 9 |
| New, Italian (1) | 1 | 1 | **1** | 0 → 0 | 0 → 0 |

Percentages are rounded down. All sets keep the same code blocks and tables. The numbers of missing texts and junk count pages.

The new pages were measured several times by now, and two of them were opened for the first version: one had lost its introduction, and `abc.es` is explained below. So they are less unseen than they were.

## Text that disappears

The old and the new text of each page were compared line by line. Every line that is nowhere in the new text was read.

| Pages | Number | Lines gone | Real text among them |
|---|---|---|---|
| Of the review, news and blogs in many languages, lists, documentation | 247 | 86 | **none** |
| Fetched for this: recipes (10), reviews of many products (8), lists (13), documentation (19), interviews (4), poems (8), link posts (10) | 72 | 24 | **none** |
| Tuning, development and pages with a paywall | 104 | 39 | **none** |

What goes is: labels of tables of contents, dates and titles that the reader shows itself, notes about the author, forms and calls to subscribe, and links to other articles. On the 122 pages of the tuning, holdout and new sets, no quote that was found before is lost, no junk is new, and no page got worse. The last two sets were only counted, not read.

The first run on the 72 pages found losses that the review did not have: product names that are links to a shop, short items of a newsletter in a class called `newsletter-html`, a part of a recipe in a class called `rn-share`, and dates that say when each entry of a list is from. They are corrected and tested.

## What changed in the text

- **The choice does not change.** `dom_smoothie` chooses on the whole page. The boxes that a rule names are taken out of its result, so text in no such box cannot get lost.
- **Boxes around the text**, found by structure: titles of other pages of the site with headings or pictures; tables of contents, if every line is also a heading of the chosen text; links with `rel=tag` or for sharing; a field for an address; rows of equal cards late on the page that say nothing but titles; a note late on the page that has the class of an author and starts with their name.
- **Limits.** A box has at most 600 letters and a quarter of the page. A table of contents may be longer. The library leaves out some headings, and then the whole table stays, because they stand only there. If all boxes together are more than a quarter of the text, all of them stay, because the page is a list.
- **Names of classes** such as `newsletter` count only for a small box, after real text, that also has a button, or a link and very few words. IDs do not count.
- **Lines that only lead to another article**, if they start with a known phrase such as "Read also:".
- **The first lines:** a repeated title, and the date if it is the one in the data of the page.
- **Introductions** may be a heading, or stand above the title if they are the description that the page gives of itself.

Dropped since the first version: rules for the name of the author alone, for lists of short links, for last headings and lists, and for a paragraph that repeats an earlier one.

## What got worse

- More junk stays than in the first version: tables of contents with a line that is no heading of the text (3 of the 319 pages of the first two rows above), and mostly notes about the author without a class that says so, and related links without headings.
- There are as many images as before on the tuning pages (192). There are 68 instead of 69 on the holdout and 101 instead of 108 on the new pages. Those were not looked at.
- Pages take longer, because each is read once more. The slowest tuning page took 0.1 to 0.8 seconds in a release build, on a computer that was busy with other work.

Cloudflare: 8 pages and their feed were fetched once. Every line of the feed is on every page, and the text is the same as before, byte for byte.

## Paywalled pages

A page is marked only if the page says why its text ends, in one of two ways:

- it ends in "…", is short, and a known sentence such as "Subscribe to continue reading" stands right after that, not in a quote;
- or it names a part as locked in its data (JSON-LD) and hides that part, which is longer than what it shows. The part has at least 300 letters if the text ends in "…", and at least 2,000 if it ends in a whole sentence, because the part may be a box of offers under a complete note. Scripts in it do not count.

Saying "not free" is not enough: 19 of the pages here say so and send the whole text. Since the review, a short text or a number of words is no sign either. Sites count scripts and comments too, and Chinese has no spaces. The hidden part is only counted, never shown.

- **False alarms: none** on the 495 pages measured: 319 of the first two rows above, 74 tuning and holdout, 48 new, 29 development and 25 with a paywall.
- **Marked:** `abc.es` and `diariovasco.com`. Both end in a whole sentence and hide the rest.
- **Missed:** `elcorreo.com`, because it hides fewer than 1,000 letters; `elespectador.com`, `haaretz.com`, `elnorte.com`, `reforma.com`, and also `slowboring.com` (two pages) and `repubblica.it`, which the first version marked.
- **Risk that is left:** a complete note is marked if the page names its box of offers as the locked part, and that box has more than 2,000 letters and more than the note. No page here has one. The boxes in the tests have about 1,300. The reader then shows the excerpt and a link, so the text is one click away. 2,000 signs of Chinese, Japanese or Korean are even more text, so these languages have no rule of their own.

## What is still wrong

Real text that the rules can still lose:

- A short paragraph in the middle of an article, in the same small box as a field for an address. It looks the same as the text of a call to subscribe. No page that was read has one.
- By hand only, a paragraph of up to 250 letters with a button, in a class such as `newsletter` or `promo`. The names `tooltip` and `subscription` are out for this reason, and so are boxes with a field for text, such as exercises, and notes by the author.

From the tuning pages, all junk but the first:

- `joshwcomeau.com`: a real paragraph in an `aside` is lost by the library.
- `fasterthanli.me`, `scattered-thoughts.net`: "this animation requires javascript".
- `dropbox.tech`, `slack.engineering`: "come work with us" as an ordinary last paragraph.
- `eli.thegreenplace.net`: "For comments, please send me an email". A rule for it was made and dropped, because "Send your photos to …" would go too.
- `bleepingcomputer.com`, `canaltech.com.br`, `theverge.com`: a promotion that is written like any paragraph, with nothing in the structure that tells it apart.

## Why it stops here

What is left is mostly text that only its meaning shows to be junk. More phrases or names of classes would raise the number on these pages and not on the next ones, as in phase 1a. Two things could help:

1. **Compare several pages of one site.** A block that is the same on many of them is not the article. This needs earlier pages of the feed at hand, and extraction sees one page at a time. It fits once original pages are kept.
2. **More pages to measure with.** These 48 were measured several times, and two of them opened.

## Not checked

- Which new pages fail, and why. Nobody looked, so that they can be used again.
- Pages for people who are signed in, and pages that a script fills.
- Text that only a style sheet hides. Style sheets are still not read, so it is shown, also when the page names it as locked.
- The message in the reader was tested in the UI tests, not looked at in the app.
- `dom_smoothie` alone takes about 3 seconds on 2 MB of signs without letters inside 200 nested boxes, in a release build. That is not new, and no limit covers it.
