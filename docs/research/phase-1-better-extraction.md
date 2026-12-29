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

1. **Compare several pages of one site.** Measured since, and not built: see the next part.
2. **More pages to measure with.** These 48 were measured several times, and two of them opened.

## Comparing several pages of one site

Measured on 2026-12-29 with a throwaway program. **Not built.** It makes many more pages good, but it also takes away real sentences, and the condition was that none is lost.

**How:** 20 sites of the catalogue whose feeds have only excerpts, drawn at random: 8 English, 6 Spanish, 6 Portuguese. Of each, the 5 newest pages, loaded once with the fetcher of the app. Half of the sites were held back, drawn before anything was loaded. The rule leaves out a block whose letters and digits are the same in the chosen text of several pages of the site. The form to test was fixed before the held back sites were opened: the same block on all 5 of 5 pages. What is junk on each page was written down before the rule ran on it.

| Pages that must have the block | Tuning (50): good | Real blocks lost | Held back (50): good | Real blocks lost |
|---|---|---|---|---|
| None, as today | 64% | | 54% | |
| 2 | 84% | 7 on 9 pages | 74% | 11 on 14 pages |
| 3 | 80% | 6 on 7 pages | 74% | 5 on 12 pages |
| **5** | **78%** | **0** | **74%** | **1 on 5 pages** |

With 2 or 3 pages, the numbers are the mean over all choices of the other pages, and the losses are those of any choice. A page counts as good when its chosen text has no junk. One reader judged that from the chosen text, not with quotes, and saw missing text only where nearly all of it was gone. So these numbers cannot be compared with those above.

**What is lost**

- **With 5 pages:** on `thewoksoflife.com`, the last paragraph of every recipe. In it the authors say that they are no nutritionists and that the values above it are estimates. That is a real warning about something in the text. If it counted as junk, the held back sites would go from 44% to 74%, and nothing real would be lost.
- **With 2 or 3 pages, also:** on `chess.com`, the paragraph that explains a tournament, in three reports about it. On `astrobitacora.com`, the line that names the source. On `brazilianspace.blogspot.com`, the greeting. On these and `pumpkin.pt`, `portswigger.net` and `thewoksoflife.com`, headings and short labels.

**Why no better rule was made from this**

- The warning of `thewoksoflife.com` and the call for donations of `healthpolicy-watch.news` look the same: a long last paragraph without a link, on every page. Only the meaning tells them apart.
- The gain comes from few sites. With 5 pages it is 2 of the 10 held back sites and 2 of the 10 tuning sites. One site is 10 points.
- One group of 5 pages for each site says little about rare losses. A series can fill 5 pages: with two more reports, the paragraph of `chess.com` would be gone too.
- The app loads a page only when somebody opens or saves an article. So the rule would do nothing for the first 4 pages of a site, and the gain in use is smaller than in the table.

**What could still work:** the same rule only for blocks of fewer than 8 words. With 5 pages it loses nothing here, and gives 78% on the tuning sites and 64% on the held back ones. But those 10 points are a single site, and this form was picked after the held back sites were seen. It needs other sites before anybody builds it.

**Found on the way:** on all 5 pages of `technologyreview.es`, the chosen text was only the foot of the page. That is corrected, see the next part.

## Pages that React sends in parts

Measured on 2026-12-29, after the comparison above.

**Why only the foot was found:** `technologyreview.es` runs on Next.js, which can send the frame of a page first. The article follows at the end in a hidden element, and a script of a few words moves it into its place. Feedstone runs no script and never shows what is hidden, so the longest text that was left stood in the foot.

**What changed:** before anything is chosen, each part goes to the place that the page's own script names, as React does it. That is no rule for one site: the words of these scripts are the same on every site that uses React in this way. What no script moves stays hidden, and so does what is hidden inside a part.

| Pages | Number | Changed | Lost |
|---|---|---|---|
| The 20 sites above, loaded again | 100 | 5, all of `technologyreview.es` | only the foot |
| Tuning and holdout | 74 | 0 | nothing |

- All 5 pages have their whole article now. 2 of them are good, from none. The other 3 end in a note about the author.
- Tuning stays at 38 of 50 (76%) and holdout at 17 of 24 (70%).
- **What is stored keeps its foot.** An article that was opened before this change is not loaded again until its entry in the feed changes. Then the article takes the place of the foot, and the reader says "Text updated", although the site changed nothing. For a saved article the foot stays, and the article waits beside it as a newer text. Nothing loads these pages again by itself: that is for the owner to decide.
- The 48 new pages of the first part are not kept anywhere, so they were not measured again. How many sites send their articles like this is not known: here it was 1 of 20, and none of the old sets.

**Not built: refusing a text because it looks wrong.** No page here needs it any more, and no sign was safe:

- **Nothing in common with the excerpt of the feed.** The feet had 7% to 19% of its longer words, and a real review on `rockdelux.com` only 29%. That is too close.
- **A short text on a long page.** That is also true of real notes.
- **All of it in the `<footer>`.** That seems safe, but no page was left to measure it with. It could help with pages whose text only a script loads.

## Not checked

- Which new pages fail, and why. Nobody looked, so that they can be used again.
- Pages for people who are signed in, and pages that a script fills.
- Text that only a style sheet hides. Style sheets are still not read, so it is shown, also when the page names it as locked.
- The message in the reader was tested in the UI tests, not looked at in the app.
- `dom_smoothie` alone takes about 3 seconds on 2 MB of signs without letters inside 200 nested boxes, in a release build. That is not new, and no limit covers it.
