# Load the Page Again: Decision and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** waits for the owner. No product code before that. It takes the place of the first version of this plan, which loaded pages again by itself.

**Goal:** Somebody who sees that an article is only the foot of its page can load the page again, and get the old text back with one click.

**Architecture:** one more entry in the reader calls `load_again`, which uses the checks of `load_full`. The new text takes the place of the shown one, which becomes a version. Neither the click nor going back deletes a text. One small migration notes where a text was loaded from and which one the user went back from. No new dependency, no request that nobody asked for.

**Size:** no longer small. The trial took about 100 lines in the store, for ways that worked and without polish. With the network, the limit and the UI it is about 400 lines without tests, an estimate.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 7, 8 and 11, `docs/security.md`, `docs/research/phase-1-better-extraction.md`.

## Questions for the owner

1. **Should the open article get a "…" menu with "Load the page again", at most once every 10 seconds for each article?** feedstone cannot tell which texts it read badly, but you can see it. *Recommended: yes*, with this sentence for `docs/security.md`, in the row "A script in the UI keeps itself alive": "It can load the page of an article again at most every 10 seconds, which can change what a saved article shows, but deletes no text that was read or saved." Price: you have to notice a bad text and click, article by article.
2. **Should the new text be shown at once, also in a saved article, with "Show the text from before" beside it?** *Recommended: yes*, because you asked for it. Prices: A login wall can take the place of the text until you go back. An update that was waiting is not offered while the loaded text is shown. After the next update of the text, or "Show the newest", the old one can only be read in the list of versions. A text that you went back from stays in that list, and is never offered again.
3. **Does "Original pages are kept" move from Phase 1 to "Later" in the roadmap?** *Recommended: yes.* Price: a page that is gone from its site cannot be read again.

## Does it hold in today's code?

Yes, with a small migration. It was tried twice on 2026-12-29 with throwaway code in the store and made-up texts. Nothing of that is in the repository.

- **What works:** `take` in `store/versions.rs`, which "Show the newest" uses, puts one text in the place of another and keeps the old one with its marks. Going back gives the old text the time at which it was first seen, so an update that came after it waits again.
- **Why a migration:** what waits is decided by time alone. A text that the user went back from is newer than the shown one, so it would be offered again, or come back by itself through `catch_up`. No column of today can say otherwise without a false date. The migration also makes the way back last after quitting, and ends the false "Text updated" for these texts.
- **A tiny page:** with less text than the excerpt of the feed, such as "Log in", the reader would show that excerpt in the place of a saved whole text. It is refused.
- **A wall can move an article into another story:** two articles of two feeds got the same wall, whose canonical link was `/login`, and the second one joined the first. With the rule below neither did.
- **Missing today:** the open article has only buttons and no menu, `load_full` does nothing when the page is there, and `save_page` lets a new text wait beside a saved one.

Not tried: the network, the UI, pages on another site than their feed, and an automatic load that brings a text which the user went back from.

## The rules

**The migration,** with the next free number (016 today, which the plans for topics and sync name too):
- `loaded_from BLOB` in `article_content` and in `article_version`: the version that was shown when the user clicked. Any other way to store a text leaves it empty.
- `set_aside INTEGER NOT NULL DEFAULT 0` in `article_version`: the user went back from this text.

1. **A click** stores the new text as the shown one, with `loaded_from`. "From before" is the text before the last click. Texts in between stay as ordinary versions, with their own `loaded_from`, so after two clicks one can go back twice.
2. **Going back** deletes nothing. The old text gets its old time, and the other one is set aside, also when it was read or saved meanwhile. It keeps those marks.
3. **A text that is set aside** never waits, and neither `catch_up` nor a load by itself puts it in place. When the site sends it again, it only stays in the list. That also holds when it is the same as a real update: the user saw it and went back. It counts again once the user loads it with a click.
4. **An article that is not saved shows its newest text, but none that is set aside.** So when an update waited, the user loaded a wall, took "saved" away and goes back, the update is shown, and the line says "Text updated". If it has less than half of the text it waits, as today.
5. **The page is refused, and nothing is stored,** when after the grouping its text is not the one that the reader shows, or when the story or the page key of the article changed.
6. **"The same text"** is one with the same title, authors and blocks (`hash`) as the shown one, compared before anything changes. So a page that now has its missing pictures is a new text. The comparison may then say "The words are the same."
7. **The text shown at the click** must still be the shown one when the new one is stored. Otherwise nothing is stored, because a newer text came meanwhile.
8. **A click asks a paused host once more,** as a click on refresh does: `is_paused` gets the time of the click.
9. **One load for each article every 10 seconds,** counted in Rust from the last click, whatever came of it. Before that the answer is `TooSoon`, without a request.
10. **What `loaded_from` names is never thinned out,** like the text that `text_of` names. So that clicks cannot fill the disk, what they store counts in the 50 MB that a feed may add in a day, with the 50 MB more for read and saved texts. Above that the page is refused.

## What the user sees

| The site answers with | In the article | What is said |
|---|---|---|
| Another text, longer or shorter | the new text; the old one is a version | "You loaded this page again on {{date}}." and "Show the text from before", in the place of "Text updated". "See what changed" and "2 versions" are there as always |
| A wall for cookies or a login at the same address, longer than the excerpt | the same: feedstone cannot tell it from an article | the same. The user sees the wall, and one click brings the text back |
| Less text than the excerpt of the feed | nothing changes | "The site did not give the article. The text stays as it was." |
| The same text | nothing changes, and nothing is stored | "The page still has the same text." |
| 404, a refusal, a pause, a known bot check or paywall, a file, another page or story | nothing changes | "The site did not give the article. The text stays as it was." |
| Nothing, or no network | nothing changes | "The site could not be reached. The text stays as it was." |
| It is asked again within 10 seconds | nothing changes | "This page was loaded a moment ago. Wait a few seconds." |

- **One rule for each new text,** whatever its length and whether or not the article is saved. The rules for texts that wait are for texts that come by themselves. Here the user looks at the result.
- **After going back** the line about the load is gone, and "2 versions" stays. A text that is set aside is in the list with the day of its click and "You went back from this one". It is never called "Newest", and "See what changed" does not choose it.
- **The new text counts as read and, in a saved article, as the saved one.** The old one keeps both marks.

## When the menu offers it

- **Where the page is stored and up to date, and the reader shows its text or only an excerpt.** The second case matters: when the foot is shorter than the excerpt, the reader shows the excerpt, and today nothing loads that page again.
- **Also where the page is stored but of no use:** "Always load the full page" is on or the feed lacks pictures, and the reader shows the text of the feed because the page is only a foot (`page_unused`). Nothing loads that page again today. If the new one is of no use either, nothing changes.
- **Not where the feed gives the whole text and nobody wants the page.**
- **Not while the page is missing or outdated.** Opening the article loads it already.
- **Not where no page may be loaded** (`is_allowed`), nor when the address of the feed is known to have a new owner. The old text would then be hidden from the history. A new owner that feedstone does not know of cannot be noticed, but the old text comes back all the same.
- **Private feeds: yes.** It is the same address as the first time, and the user asked. **Feeds at home:** pages at home are never loaded, so there is nothing to load again. A page on the internet that such a feed links to is like any other.

**`docs/security.md`** gets only the sentence in question 1, once the owner approves it. The load has the same limits and checks as the first one, the UI names only the article, and that a site sees when an article is opened is an accepted risk already.

## Not now: loading again by itself

It would repair articles without a click. But no sign says which were read badly: feet were found on 1 site of 20, and it would load every stored page again when its article is opened, also the good ones, after each improvement. It needs a number for each reading and rules for texts that nobody asked for: when they wait, what a wall does, and when to stop asking. If the menu is used often, this is the next step.

## Not now: keeping original pages

It would repair articles whose page is gone, also offline, and tell for certain whether the site or feedstone changed a text. It cannot repair what was opened before it is built. Measured with 72 pages of the test set: 49 KB for each page, packed with zlib, so about 49 MB for 1,000 pages, and 6 ms to read one again. The price is foreign HTML on the disk, with the tokens that may be in it, rules for private feeds and for deleting, a table and a folder. We know of no saved article that needs it. The first one whose text is broken and whose page is gone is the reason to build it. A page that is not kept today cannot be kept later.

## Global constraints

- All rules of `AGENTS.md`. SQL only in `store`, core without Tauri, every text in English, Spanish and Portuguese. No test reaches the internet.
- The automatic load, "Text updated", texts that wait and "Show the newest" stay as they are. Their present tests do not change.

### Task 1: Core loads again and goes back
**Files:** a new `store/sql/016_loaded_again.sql`, `store/{migrations,articles,versions}.rs`, `pipeline/{mod,page}.rs`, and the literal of `Article` in the tests of `desktop/src/view.rs`, so that desktop compiles. Tests: `tests/it/{versions,pages}.rs`. `take_back_13_and_later!` in `tests/it/common/mod.rs` must drop the new columns, or tests of old libraries fail.

**Produced:** `Article.can_load_again: bool`. `History.loaded_again_at: Option<Timestamp>`, which is there only while one can go back, and then `updated_at` is empty. `VersionInfo.is_set_aside: bool`. `pipeline::load_again(article: Uuid, clicked: Instant, f: &Fetcher, pace: &Pace, s: &Store) -> Result<Again, PipelineError>` with `enum Again { Loaded, Same, Unusable, Overtaken }`, where `Overtaken` is rule 7. `Store::show_before(&self, article: Uuid) -> Result<(), StoreError>`, with `NotFound` when there is no text from before.

- [ ] Write the tests of the store, and see them fail:
  - A foot, the whole article, a wall, and back twice, saved and not saved: three versions, all marks kept, nothing waits. Then another feed joins the story and "saved" changes: the same text is shown. The same after the store is opened anew.
  - The loaded text is saved, then back: it stays in the list, marked as saved. The foot comes again after the whole article: that is no "same text", and the whole article stays.
  - An update waits, then a wall, and back: it waits again. The same with "saved" taken away before going back: the update is shown, and a much shorter one waits. The loaded text is that update, and back: it is not offered.
  - The entry changes, and a load by itself brings the text that was set aside: not shown, not offered, no second load. Another text comes: as today, and `show_before` gives `NotFound`.
  - Less text than the excerpt; a foot shorter than the excerpt; the same text while an update waits; the same words with new pictures; `page_unused` with a better page and with another foot; 40 versions, and the one from before is still there.
  - The feed has reached its limit of the day: refused, and no other text goes for it.
  - Hostile: two articles of two feeds get a wall with the canonical link `/login`, and one gets that of a story which exists. Nothing changes. A known new owner, a damaged `loaded_from`, and one that names a version of another article.
- [ ] Write the tests of the network, with a local server: one request for each click; a paused host is asked once; 404, 500, no answer, a file, a page that is too large or too deep; the shown text changes during the load. Hostile: a redirect to a login, the home page, another site and a private address. `can_load_again` for each case of "When the menu offers it".
- [ ] Implement. Both ways end with the steps of `save_page` for merging, lists, pictures and search, and going back then calls `catch_up`. Run both files, `simplify`, both files again. Commit: `feat: core can load a page again and go back`.

### Task 2: The app
**Files:** `crates/desktop/src/{api,backend,commands,view,lib}.rs`, `build.rs` and the list of capabilities, `ui/src/api/`, `ui/src/reader/{Reader,Versions}.tsx`, `ui/src/reader/useVersions.ts`, `ui/src/commands/`, `ui/src/locales/{en,es,pt}.json`. Tests beside them.

**Produced:** the commands `load_page_again(id)` and `show_text_before(id)`, and `canLoadAgain`, `loadedAgainAt` and `isSetAside` in the types for the UI.

- [ ] Write the tests, and see them fail. Backend: a second click within 10 seconds, or during a load, asks nobody, also after a failure, and another article may load; a failure leaves no error in the article when it is opened again. UI: the menu only with `canLoadAgain`, and not beside an old version; each line of the table; all with the keyboard and for a screen reader; an answer that comes after the user went to another article is not shown there.
- [ ] Implement, with `UPDATE_TYPES=1`. Run these tests, `pnpm lint`, `pnpm typecheck`, `simplify`, and the tests again.
- [ ] Docs: the design (sections 7, 8 and 11), `docs/decisions.md` with the exception for saved texts, the glossary ("Set aside"), the roadmap, the approved sentence in `docs/security.md`, and in the research the part "What is stored keeps its foot". Then all suites once. Commit: `feat: "Load the page again" in the open article`.
