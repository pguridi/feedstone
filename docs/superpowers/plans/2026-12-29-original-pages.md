# Load the Page Again: Decision and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** waits for the owner. No product code before that. It takes the place of the first version of this plan, which loaded pages again by itself.

**Goal:** Somebody who sees that an article is only the foot of its page can load the page again, and get the old text back with one click.

**Architecture:** one more entry in the reader calls `load_again`, which uses the checks of `load_full`. The new text takes the place of the shown one, which becomes a version. No migration, no new dependency, no request that nobody asked for.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 7, 8 and 11, `docs/security.md`, `docs/research/phase-1-better-extraction.md`.

## Questions for the owner

1. **Should the open article get a "…" menu with "Load the page again"?** feedstone cannot tell which texts it read badly, but you can see it. *Recommended: yes.* Price: you have to notice it and click, article by article.
2. **Should the new text be shown at once, also in a saved article, with "Show the text from before" beside it until you quit feedstone?** *Recommended: yes*, because you asked for it. Price: after quitting, the old text can still be read under "2 versions", but no longer be put back.
3. **Does "Original pages are kept" move from Phase 1 to "Later" in the roadmap?** *Recommended: yes.* Price: a page that is gone from its site cannot be read again.

## Does it hold in today's code?

Yes, with four things that are missing. It was tried on 2026-12-29 with throwaway code in the store and 6 tests, all with made-up texts. Nothing of that is in the repository.

- **What works:** `take` in `store/versions.rs`, which "Show the newest" uses, puts one text in the place of another and keeps the old one. Going back with the time at which the old text was first seen gave exactly the article from before: saved and not saved, in a story of two feeds, and with the excerpt shown because the foot was shorter.
- **A real update that waits is not lost.** After going back it waits again, and the reader offers it as before.
- **Missing 1: the open article has no menu.** Its toolbar has only buttons. The "…" menu is new. The list of commands gets the same entry.
- **Missing 2: `load_full` does nothing for an article that has its page,** and `save_page` lets a new text wait beside a saved one. Both need a way for a load that the user asked for.
- **Missing 3: nothing puts an older text back.** "Show the newest" goes only forward.
- **Missing 4, found by the trial:** when the new page has less text than the excerpt of the feed, such as "Log in", the reader would show the excerpt in the place of a whole saved text. So a page that the reader would not show is refused, and nothing changes.

Not tried: the network, the UI, a page on another site than its feed, and loading twice in a row.

## What the user sees

| The site answers with | In the article | What is said |
|---|---|---|
| Another text, longer or shorter | the new text; the old one is a version | "You loaded this page again." and "Show the text from before", in the place of "Text updated". "See what changed" and "2 versions" are there as always |
| A wall for cookies or a login at the same address, longer than the excerpt | the same: feedstone cannot tell it from an article | the same. The user sees the wall, and one click brings the text back |
| Less text than the excerpt of the feed | nothing changes | "The site did not give the article. The text stays as it was." |
| The same text | nothing changes, and nothing is stored | "The page still has the same text." |
| 404, a refusal, a known bot check or paywall, a file, another page | nothing changes | "The site did not give the article. The text stays as it was." |
| Nothing, or no network | nothing changes | "The site could not be reached. The text stays as it was." |

- **One rule for each new text,** whatever its length and whether or not the article is saved. The rules for texts that wait are for texts that come by themselves. Here the user looks at the result.
- **Going back** gives the old text its old time and its marks again, and deletes the new one, unless it was there before. It is offered only as long as the loaded text is the shown one: not after an update or "Show the newest".
- **Loading twice** first goes back in the same transaction. So "from before" is always the text before the first click, and walls do not pile up.
- **An update that waits** while the new text is shown stands in the list of versions, but is not offered. If the user quits then, it stays there.
- **After quitting,** the line says "Text updated" with the day of the click. That is not wrong, but it no longer says who did it. More would need a migration.
- **The new text counts as read and, in a saved article, as the saved one.** The old one keeps both marks.

## When the menu offers it

- **Where the page is stored and up to date, and the reader shows its text or only an excerpt.** The second case matters: when the foot is shorter than the excerpt, the reader shows the excerpt, and today nothing loads that page again.
- **Not where the feed gives the whole text.** The page adds nothing there, and who wants it has "Always load the full page".
- **Not while the page is missing or outdated.** Opening the article loads it already.
- **Not where no page may be loaded** (`is_allowed`), nor when the address of the feed is known to have a new owner. The old text would then be hidden from the history. A new owner that feedstone does not know of cannot be noticed, but the old text comes back all the same.
- **Private feeds: yes.** It is the same address as the first time, and the user asked. **Feeds at home:** pages at home are never loaded, so there is nothing to load again. A page on the internet that such a feed links to is like any other.

**`docs/security.md` needs no new text.** The load has the same limits and checks as the first one, the UI names only the article, and that a site sees when an article is opened is an accepted risk already.

## Not now: loading again by itself

It would repair articles without a click. But no sign says which were read badly: feet were found on 1 site of 20, and it would load every stored page again when its article is opened, also the good ones, after each improvement. It needs a migration and rules for texts that nobody asked for: when they wait, what a wall does, and when to stop asking. If the menu is used often, this is the next step.

## Not now: keeping original pages

It would repair articles whose page is gone, also offline, and tell for certain whether the site or feedstone changed a text. It cannot repair what was opened before it is built. Measured with 72 pages of the test set: 49 KB for each page, packed with zlib, so about 49 MB for 1,000 pages, and 6 ms to read one again. The price is foreign HTML on the disk, with the tokens that may be in it, rules for private feeds and for deleting, a table and a folder. We know of no saved article that needs it. The first one whose text is broken and whose page is gone is the reason to build it. A page that is not kept today cannot be kept later.

## Global constraints

- All rules of `AGENTS.md`. SQL only in `store`, core without Tauri, every text in English, Spanish and Portuguese. No test reaches the internet.
- The automatic load, "Text updated", texts that wait and "Show the newest" stay as they are. Their present tests do not change.

### Task 1: Core loads again and goes back
**Files:** `crates/core/src/store/{articles,versions}.rs`, `crates/core/src/pipeline/{mod,page}.rs`. Tests: `tests/it/versions.rs`, `tests/it/pages.rs`.

**Produced:** `Article.can_load_again: bool`, and in `desktop/src/view.rs` its value in the article of the tests, so that desktop compiles. `pipeline::load_again(article: Uuid, before: Option<&Before>, f: &Fetcher, pace: &Pace, s: &Store) -> Result<Again, PipelineError>`, with `enum Again { Loaded(Before), Same, Unusable }`. `Before` is opaque: the article that was loaded, which in a story can be another than the one that stands for it, the old version, whether the new text was there already, and the hash of the new text. `Store::is_loaded_again(&self, before: &Before) -> Result<bool, StoreError>` and `Store::show_before(&self, before: &Before) -> Result<(), StoreError>`, which gives `NotFound` when another text is shown by now.

- [ ] Write the tests, and see them fail. Store: a foot, saved and not saved, and back to an equal `Article`; a foot shorter than the excerpt; an update that waits, then a short wall, a long wall and the text of that update, and back; the same text while an update waits; less text than the excerpt changes nothing; twice, then back; a story of two feeds; marks for read and saved; "no longer saved" keeps the new text; back after an update gives `NotFound`.
- [ ] Network, with a local server: one request for each click; 404, 500, no answer, a paused host, a file, a page that is too large or too deep. The entry changes during the load: `Unusable`, and the usual load follows. Hostile: a redirect to a login, to the home page, to another site and to a private address; a known new owner; `can_load_again` for each case of "When the menu offers it".
- [ ] Implement. Both ways end with the steps of `save_page` for merging, lists, pictures and search. Run both files, `simplify`, both files again. Commit: `feat: core can load a page again and go back`.

### Task 2: The app
**Files:** `crates/desktop/src/{api,backend,commands,view,lib}.rs` with the manifest and list of capabilities, `ui/src/api/`, `ui/src/reader/{Reader,Versions,useVersions}.tsx` or `.ts`, `ui/src/commands/`, `ui/src/locales/{en,es,pt}.json`. Tests beside them.

**Produced:** the commands `load_page_again(id)` and `show_text_before(id)`. `ArticleView` has `canLoadAgain` and `wasLoadedAgain`. The backend holds one `Before` for each article until the app ends.

- [ ] Write the tests, and see them fail. Backend: a second click during a load asks nobody; a failure leaves no error in the article when it is opened again; `wasLoadedAgain` ends with an update. UI: the menu only with `canLoadAgain`, and not beside an old version; each line of the table; both lines with the keyboard and for a screen reader; an answer that comes after the user went to another article is not shown there.
- [ ] Implement, with `UPDATE_TYPES=1`. Run these tests, `pnpm lint`, `pnpm typecheck`, `simplify`, and the tests again.
- [ ] Docs: the design (sections 7, 8 and 11), `docs/decisions.md`, the roadmap, and in the research the part "What is stored keeps its foot". Then all suites once. Commit: `feat: "Load the page again" in the open article`.
