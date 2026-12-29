# Original Pages: Decision and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** waits for the owner. No product code before that.

**Goal:** When feedstone learns to read a page better, articles that were opened before get the better text.

**Recommendation:** load the page again when such an article is opened (part A). Do not keep original pages for now (part B is planned here, and is built only if the owner wants it).

**Architecture (A):** each stored page text gets the number of the extraction that made it. Opening an article with an older number loads its page once more, through `load_full` and all its checks. A better text takes the place of a fragment; any other waits beside the old one.

No new dependency in A or B. **Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 7 and 8, `docs/security.md`, `docs/research/phase-1-better-extraction.md`.

## Questions for the owner

1. **Should feedstone load a page again when you open an article that an older version read badly, and keep no original pages for now?** "Original pages are kept" then moves from Phase 1 to "Later" in the roadmap. *Recommended: yes.* Price: a page that is gone from its site by then cannot be read again.
2. **May the new text replace the old one by itself only when the old one was a fragment, with less than half of the text?** Otherwise you go on seeing the old one, and a line offers the new one. *Recommended: yes.* Price: a small repair needs a click.
3. **Does a saved article always keep the text that you saved, even a fragment, until you click?** *Recommended: yes.* It is your rule of 2026-12-28 for saved texts. Price: one click for each saved article that has only its foot.
4. **Should the line say "feedstone read this page again" instead of "Text updated"?** *Recommended: yes.* Nobody knows then whether the site changed anything. Price: if it did change something between the two readings, the line does not say that.
5. **If original pages are kept one day: never those of private feeds or of your home network, and gone at once when you remove the feed, except for saved articles?** *Recommended: yes.* Price: Undo brings the feed back, but not those pages.
6. **Are the texts for `docs/security.md` below approved, that of B only for the day it is built?** *Recommended: yes.*

## 1. Is it worth it?

**Keeping pages does not repair what #65 was about.** Those articles have only their foot, and their pages were never kept. Only a new request can bring the text. Keeping helps only with mistakes that are found after it is built.

| | Nothing | **A: load again when opened** | B: keep the pages |
|---|---|---|---|
| Articles that have only their foot today | stay so, until their entry in the feed changes | **repaired when opened** | stay so |
| Mistakes found later | stay | repaired when opened, if the page is still there | repaired for 30 days, and always for saved articles, also offline |
| Page gone, or behind a login by now | stays | stays | repaired |
| Did the site change the text, or did we read it differently? | - | not known | known |
| Requests | none | one for each such article and number, when it is opened | none |
| Disk for 1,000 opened pages | 0 | 0 | about 49 MB |
| Foreign HTML on the disk, with what is in it | no | **no** | yes |
| Size, an estimate, without tests | 0 | about 150 lines and a migration | about 600 more lines, a table and a folder |

A was first estimated at 60 to 100 lines. The rules for saved texts and for "Text updated" add to that.

**Why A:** it is the only one that repairs what is broken now. It writes nothing hostile to the disk, and an opened article is one that somebody wants to read. **Why not B now:** its own gain is saved articles whose page is gone and whose text was read badly. We know of none. **What speaks for B:** a page that is not kept today cannot be kept later. If a saved article turns out to be broken and its page is gone, that is the moment to build B. **Not known:** how often people open an article again, and how many stored pages have only a foot. It was 1 site of 20 in the research.

## 2. What was measured

On 2026-12-29, in a release build, one page after the other, with 72 of the 74 pages of the test set. The other two have no file there. No request was made.

| KB for each page | Mean | Median | 9 of 10 below | Largest |
|---|---|---|---|---|
| The page as UTF-8 | 227 | 133 | 434 | 1,999 |
| **The same, zlib level 6** | **49** | 30 | 79 | 288 |
| Without styles, SVG, comments and scripts that we do not read, zlib 6 | 17 | 14 | 30 | 55 |
| For comparison: the blocks and text that are stored today | 31 | 19 | 59 | 251 |

| Milliseconds for each page | Mean | 9 of 10 below | Longest |
|---|---|---|---|
| Pack | 2.3 | 4.1 | 12.1 |
| Unpack | 0.4 | 0.7 | 1.8 |
| Read again, with metadata and tags | 6.2 | 10.2 | 69.9 |

- The leaner page gave the same blocks and text on all 72. Metadata was not compared, and none of these pages sends its text late as in #65.
- Level 9 of zlib saves nothing. 15 MB of a single letter pack to 15 KB. So the packed size says nothing about the real one.

## 3. Part A: when a page is read again, and what the user sees

- **The number:** `pub const EXTRACTION: u32 = 1` in `extract/mod.rs`. Pages from before count as 0. It grows only when a change brings back real text, never for less junk alone. Before it grows, `score` and the comparison of the research must show that no real line is lost.
- **When:** only when the user opens the article. Nothing runs at the start, in the background or because of a list, so neither start nor battery notice it. `Pace` and its pauses hold as for each page.
- **Where the feed is enough** no page is loaded, as today.
- **After a failure** the old text stays and no error is shown, because there is something to read. It is tried once for each start of the app. After 404 or 410 the old text gets the new number, and the site is not asked again.

What happens with the new text, when the entry in the feed is still the same one. In each case the stored page then has the new number, so there is no second request.

| The new reading | Not saved | Saved |
|---|---|---|
| The old one has less than half of its length | takes the place; the old one becomes a version | waits, with a line |
| It has less than half of the old one | is dropped | is dropped |
| Other words | waits, with a line | waits, with a line |
| No other words that count | takes the place without a trace, as today | is dropped |

- **The lines:** "feedstone read this page again on {{date}}." in the place of "Text updated", and "feedstone read this page again on {{date}}. You see the text from before." with the button "Show the newest" when it waits. "See what changed" and "3 versions" work as they do now.
- **Versions keep their meaning:** a text as it was from a certain moment on. A mark says that a text came from reading again, so nothing claims that the site changed it. When the entry in the feed did change, all is as today, with "Text updated".
- **A new extraction that is worse:** losing more than half is noticed and dropped. Losing less waits beside the old text, and the user sees the difference. A foot that was replaced is still a version. For all users the way back is a next number with the corrected rules. A small loss that nobody looks at is not noticed.

## 4. Part B: how pages would be kept

**What:** the whole page as `Response.body` has it, in UTF-8, with its final address. Not the leaner one: it is a third of the size, but #65 needed scripts that nobody would have kept before. What the next repair needs is not known.

**Where:** a file for each page in a folder `originals` beside that of the images, and a row in `raw_page`. Not in the database, for three reasons: each migration copies the whole database, and two copies stay. Deleted rows leave their bytes in the file. And the database would not get smaller again. **How:** zlib level 6 with `flate2`, which is there already. The file is named after the SHA-256 of its content, is private (0600), and is written under another name first.

| Limit | Value |
|---|---|
| One page, packed | 1 MB, otherwise it is not kept. The largest measured one has 288 KB |
| One page, unpacked | 15 MB: the 5 MB of a page can become three times as much in UTF-8. Reading stops there |
| Not saved | 30 days, and 300 MB together. The oldest go first |
| Saved | always, up to 1 GB together. Above that no new ones are kept, and none is deleted |

**Space:** about 49 MB for 1,000 pages. Somebody who opens 30 pages a day has about 44 MB after a month, and 5 saved ones a day add about 90 MB a year. **Backups:** those of the migrations have only the rows. After going back to one, a row without its file counts as no page, and a file without a row is deleted by the daily cleaning after 24 hours. Time Machine copies the folder like the rest of the app's data.

**Reading again:** an article that is opened comes first, before any request. Then the saved ones, the newest first: after the first refresh, one every 2 seconds, off the main thread. 1,000 pages are about 7 seconds of computing in half an hour, so no rule for the battery is needed. Others wait until they are opened. The table of part A holds, but here the HTML is the same, so a difference is certainly ours. Without a kept page, A does its work.

**Deleting for real:** `remove_feed` keeps the articles today, for Undo. The original pages of articles that are not saved go at once all the same: first the rows, then the files. When a feed is marked as private, all of its pages go, also of saved articles. An SSD, a snapshot or Time Machine can still have the bytes. No app can promise more.

## 5. Security: proposed texts for `docs/security.md`, which stays unchanged until the owner approves

**For A**, one row under "Threats and defences":

| Threat | Defence |
|---|---|
| A page that is loaded again is another one by now | It passes the same checks as the first time: address, redirect, other page, new owner of the feed. A saved text never gives way by itself, and any other only when it was a fragment. The old one stays as a version |

And under "Accepted risks": "When feedstone reads pages better, a site can see that an article from before was opened again, once for each article and improvement."

**For B**, only when it is built:

| Threat | Defence |
|---|---|
| Hostile pages stay on the disk | They are only data for our own extraction, which checks them again before it parses. No command gives the UI a page, its file or its address, and no custom protocol serves the folder. The files are packed, private, and have neither a type nor a name from outside |
| A packed bomb | At most 1 MB is read of a file and 15 MB unpacked, whatever its row says. A file whose SHA-256 is not its name is deleted and not unpacked |
| A page that makes the extraction hang or crash | It is given the new number before it is read, so it is tried once and not at each start |
| Secrets in pages and addresses | Nothing is kept of a private feed, of one at home, of an address that looks private, or of a page that came from a private address. Pages are never logged, exported or synced, and never go to an AI. Requests have no cookies, so a page has no session of the user |
| A page outlives its feed | It goes when the feed is removed or becomes private, or after 30 days. Only those of saved articles stay, and only if the feed is not private |

And under "Accepted risks": "A page can hold a token that nothing tells apart, such as a link for one reader in its text. Another program of the same user can read the kept pages, and a disk or a backup can have deleted ones."

## Global constraints

- All rules of `AGENTS.md`. SQL only in `store`, core without Tauri, every text in English, Spanish and Portuguese.
- One migration for A and one for B. The next free number is 016. The plans for topics and for sync name 016 too, so whoever comes later takes the next one. Its fingerprint goes into `a_released_migration_never_changes`.
- No test reaches the internet, and no page of others goes into the repository. Tests make their pages.
- Each task runs only the tests it touches, then `simplify`, then those tests again, then its commit. Whole suites run once, at the end of A.

**Review focus:**
- An article is opened twice quickly, or in the middle of a refresh: one request, and no text is lost.
- A saved article joins a story of several feeds: the saved text stays, and the number belongs to the article that was loaded.
- The page is a login or cookie wall by now, longer than the old foot: `is_other_page` and the paywall rules decide first. What passes them replaces only a fragment, which stays as a version.
- The computer is offline: the old text is there at once, without an error.
- The app goes back to an older version and forward again: a higher number is never loaded again.

## Part A

### Task 1: The number, and what becomes of a new reading
**Files:** `extract/mod.rs`, new `store/sql/016_readings.sql`, `store/{migrations,articles,versions}.rs`. Tests: `tests/it/versions.rs`, `store/migrations.rs`.

**Interfaces, produced:**
- `extract::EXTRACTION: u32`.
- In `article_content`: `extraction INTEGER NOT NULL DEFAULT 0` and `is_reread INTEGER NOT NULL DEFAULT 0`. In `article_version`: `is_reread`, the same.
- `Article.page_is_old_reading: bool`: the stored page has a number below `EXTRACTION`. It never changes `page_outdated`, which can mean another story.
- `History.is_reread: bool` for the shown text, and `Why::Reread` for one that waits.
- `Store::count_as_reread(&self, article: Uuid) -> Result<(), StoreError>`: gives the stored page the current number.

The table of section 3 goes into `place_of_page`, after the check whether the page is shown. A page is a new reading when the stored one has a lower number and the same fingerprint of the entry. `show_newest` leaves the number as it is.

- [ ] Write the tests, and see them fail:
  - `a_fragment_gives_way_to_a_new_reading`: 50 words, then 500 others. The new text is shown, the old one is a version, `is_reread` is true.
  - `a_new_reading_waits_beside_a_whole_text`: 500 words, then 450 with one paragraph changed. The old one is shown, `why` is `Reread`. After `show_newest` the new one is.
  - `a_saved_fragment_stays_until_the_user_asks`: the first case, saved.
  - `a_much_shorter_reading_is_dropped`: 500 words, then 50. No version is made, and `page_is_old_reading` is false.
  - `a_changed_entry_is_an_update`: another fingerprint gives `is_reread` false.
  - `a_library_from_before_has_old_readings`: a database of version 15 with a page.
  - Hostile: `a_new_owner_does_not_replace_a_saved_fragment`, with `get_new_owner`, and `a_damaged_number_is_an_old_reading`.
- [ ] Implement, run `scripts/queue.sh --small cargo nextest run -p feedstone-core --test it versions::`, and see them pass.
- [ ] Commit: `feat: a page text knows which extraction made it`.

### Task 2: Load it again when it is opened
**Files:** `pipeline/page.rs`, `crates/desktop/src/backend.rs`. Tests: `tests/it/pages.rs` of core, and the tests of the backend.

**Interfaces, consumed:** `page_is_old_reading` and `count_as_reread` of Task 1. `needs_page` and `load_full` keep their signatures, and `has_page` is also false for an old reading.
- [ ] Write the tests, with a local server, and see them fail:
  - `an_old_reading_is_loaded_once`: open twice, one request.
  - `a_page_with_the_current_number_is_not_loaded`.
  - `a_page_that_is_gone_is_not_asked_again`: 404, and then 410. The old text stays.
  - `a_failure_keeps_the_text_and_shows_no_error`: 500 and no network. Opened again, no second request until the app starts anew.
  - `a_refresh_loads_no_old_reading`.
  - Hostile: `a_page_that_leads_elsewhere_by_now_changes_nothing`, with a redirect to another site, to the home page and to a private address. `a_page_that_is_too_large_or_too_deep_changes_nothing`.
- [ ] Implement. The backend leaves out the error when the article has an old reading, and remembers the try in `pages`.
- [ ] Run both test files, and see them pass. Commit: `feat: a page that was read badly is loaded again when opened`.

### Task 3: What the reader says
**Files:** `crates/desktop/src/view.rs` and its types for the UI, the versions line in `ui/src/reader/`, `ui/src/locales/{en,es,pt}.json`. Test: `ui/src/reader/Versions.test.tsx`.

**Interfaces, consumed:** `History.is_reread` and `Why::Reread`.
- [ ] Write the tests, and see them fail: `a page that was read again does not say "Text updated"`, and `a new reading that waits offers "Show the newest"`, in the three languages.
- [ ] Implement with the words of section 3 and `UPDATE_TYPES=1`. Run the tests of the file, `pnpm lint` and `pnpm typecheck`.
- [ ] Update the design (sections 7, 8 and 11), `docs/decisions.md`, the roadmap, the glossary ("Reading: the text that one extraction made of a page") and, as approved, `docs/security.md`. In the research, "What is stored keeps its foot" is over.
- [ ] Run all suites once. Commit: `feat: the reader says when a page was read again`.

## Part B, only if the owner wants it

### Task 4: Keep pages
**Files:** new `originals.rs` and `store/originals.rs`, a migration with `raw_page (article_id, file, final_url, loaded_for, loaded_at, size)`, `pipeline/page.rs`, `backend.rs` (`clean`). **Produced:** `Originals::{keep(article, &Response), read(article) -> Option<Response>, clean(now)}`. A failure to keep never fails the load.
- [ ] Tests: a page comes back byte for byte; 30 days, and saved ones stay; above 300 MB the oldest go; above 1 GB of saved ones nothing new; a full disk changes nothing for the reader; a file without a row, and a row without a file. Hostile: a bomb behind a small row, a changed file, a link in the place of a file, a page above 1 MB packed.
- [ ] Commit: `feat: original pages are kept for 30 days`.

### Task 5: Never keep, and delete for real
**Files:** `store/{feeds,folders,replace,originals}.rs`, `originals.rs`.
- [ ] Tests: nothing is kept of a private feed, a feed at home, an address with a token, or a name that leads to a private address; removing a feed or folder and replacing a feed delete rows and files at once; saved ones stay; Undo works without them; "private" deletes all; what an end of the app leaves is cleaned up; no command and no type for the UI has a page.
- [ ] Commit: `feat: original pages go with their feed`.

### Task 6: Read kept pages again
**Files:** `pipeline/page.rs`, new `pipeline/reread.rs`, `crates/desktop/src/refresh.rs`.
- [ ] Tests: an opened article asks no site when its page is kept; saved ones follow, the newest first, one every 2 seconds by the clock of the test; nothing before the first refresh; a page that panics is tried once; a damaged file is loaded again by part A.
- [ ] Update the docs as in Task 3, run all suites once. Commit: `feat: kept pages are read again`.
