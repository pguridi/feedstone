# Earlier Versions of an Article: Design and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** approved by the owner on 2026-12-28, with all six recommendations. The additions to `docs/security.md` are not approved yet. Work starts when what "Order and ownership" names is in `develop`.

**Goal:** When a site changes or cuts an article, the text from before stays. The reader says that there was an update, shows what changed, and switches between the versions.

**Architecture:** `article_content` goes on holding the one text that is shown. Every other text of the article, earlier or newer, is a row in a new table, whole and compressed. So lists, search, merging and pictures read what they read today. A new text either takes the place of the shown one or waits beside it. Two texts are compared in core, as plain words, with a fixed number of steps.

**Tech Stack:** as in 1d. New in core: `flate2` (MIT or Apache-2.0), which `desktop` uses already. No crate for the comparison: see "Comparing".

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 6, 7, 8 and 11, and `docs/security.md`.

**Mockup:** one HTML page with two variants and 16 screenshots, with the coordinator, who gives them to Task 6. They are not in the repository.

**Parts:** A, Tasks 1 and 2, only keeps the texts. It is small and should land soon, because a text that is replaced before it is lost for good. B, Tasks 3 to 7, shows them.

**Not here:**
- Looking for new versions. feedstone notices a change only in what it fetches anyway: the feed at each refresh, and a page when the article is opened and its entry has changed. A site that corrects a page and not its feed goes unnoticed.
- Comparing pictures, links, authors and dates. Old versions show them, the comparison has only words.
- Versions in the search, in exports, and in lists of their own.

## Decided by the owner

On 2026-12-28: earlier versions of an article are kept when a newer one changes or removes text. One can see that there were updates, see the differences, and switch between the versions.

## Questions for the owner, all answered as recommended

1. **Should a saved article go on showing the text that you saved?** A quiet line says that there is a newer one, with "Show the newest". *Recommended: yes.* Today a correction of the site's own replaces a saved text, if it is at least half as long.
2. **If the newest text of an article that is not saved has lost more than half, should the fuller one stay in place, with a line that says so?** *Recommended: yes.* Such a text is mostly a cut feed or a login page.
3. **Where are the versions?** A: one line under the date, "Text updated 28 December, 14:10. See what changed. 3 versions". B: a button "3 versions" at the top, always in the same place. *Recommended: A.* It says when, it stands where one starts to read, and it is not there for the many articles that never changed.
4. **How much is kept?** *Recommended:* for each article the first text, all that you read or saved, and up to 30 others or 3 MB. Above that, those that followed each other fastest go first.
5. **Do versions stay as long as the article, also when the site took a text back on purpose?** *Recommended: yes*, on this computer only.
6. **Should an article that changed come back to Home, or get a mark in the lists?** *Recommended: no.* Done stays done and read stays read. The line in the reader is enough.

## What was measured

On 2026-12-28, with feedstone's own parser and blocks: 48 starter feeds and 32 others, mostly news. 78 could be read. Pairs a day and a week apart are copies from the Wayback Machine, which has only some feeds. The rule is that of "What counts as a change".

**How often texts change**

| Between two copies | Entries in both | Any difference | A new version |
|---|---|---|---|
| 2 minutes, 78 feeds | 3,373 | 5 | 4 |
| about 10 minutes, 78 feeds | 3,311 | 33 | 12 (0.4%) |
| a day, 18 starter feeds | 153 | 7 | 1 |
| a day, 12 news feeds | 126 | 10 | 4 (3%) |
| a week, 17 starter feeds | 116 | 0 | 0 |
| under a day, 72 pages of the test set | 72 | 10 | 6 (8%) |

- Blogs hardly change. News do, in the first hours. Most changes are small: a median of 2 to 3% of the words, and often only the title.
- **No text lost half of its words** in any pair. Cut texts are rare, so what happens to them is tested with made-up ones.
- 18 of 20 entries of Hacker News "changed" in 7 minutes, only in points and comments. Without the rule they would be the most frequent versions.
- 198 entries give a date of publishing and one of changing. 97 were changed more than 2 minutes later, half of those after more than 8 hours. That comes from only 10 feeds.

**Size and time**

| | |
|---|---|
| 100,000 articles today | 1,093 MB |
| One earlier version for **every** article, whole | + 757 MB |
| The same, compressed | **+ 275 MB** |
| For 3 to 50 changed articles of 100 | + 8 to 140 MB |
| Six changed pages: whole / compressed / only the paragraphs that differ | 26.4 / 8.5 / 0.6 KB each |
| Reading both texts and deciding whether it is a version | 0.4 ms for each changed entry |
| Saving a changed entry with and without keeping the old one | 0.2 ms more in one run, no difference in the other |

Unchanged entries cost nothing, because their fingerprint ends the work before. With 300 feeds and 1,000 changed entries, a refresh takes well under a second more.

**Not measured:** how often articles of all feeds change over weeks (the archive has few feeds, and old entries leave a feed), how pages change over weeks, and a whole refresh in the app with 300 feeds. Task 7 counts versions in the owner's daily use.

## What a version is

**The text of one article from one source of one site, as it was from a certain moment on.** It has its title, authors, dates, tags, blocks, the entry that it came with, the address that it came from, and when feedstone first saw it. That time is ours: sites often give none, or a wrong one.

- **Never mixed.** A version is stored whole. No title of one goes with the text of another.
- **Whole and compressed, not as differences.** Differences are 14 times smaller, but each needs its neighbours: one that is dropped or damaged takes others along. 275 MB in the worst case does not justify that.
- **One site.** The history has only texts of the same article from the same site as the shown one: `is_same_host` for the feed's own text, `same_page` for a page of another site that is shown alone. A text of another feed in the same story, or of another site, stays stored and out of sight.
- **Feed and page.** Both are in the history when they are of one site, with "From the feed" and "From the page" only if both occur. An excerpt is left out when there is a whole text. "Text updated" compares only texts of the same source.
- **An entry that becomes another story** under the same ID keeps its old text as a version too. The comparison then says that the two have too little in common.

### What counts as a change

Compared are the title and the lines of text (paragraphs, headings, list items, cells, captions, code), as words, without capitals, spaces, soft hyphens, kinds of quotes, and punctuation around words.

Left out are:
- lines that are only links, such as "related" and "read more",
- plain paragraphs and captions with a digit and without the end of a sentence, such as dates, counters, reading times and "93 points",
- addresses of links and pictures, dates, tags, and authors.

Found while building Task 1:
- Only a line of at most 100 characters can be a counter, and none in Thai or Lao, which end no sentence with a mark. Otherwise a long paragraph without a full stop would change without a trace.
- When neither text has any other line, and no title, the lines left out are compared after all. "12 dead in the harbour" can be a whole post.
- Code is compared with its marks and capitals, because `!a` is not `a`.

A number in a title, a heading, a list or a sentence counts: "12 dead" and "15 dead" are two versions.

When nothing that counts has changed, the new text takes the place of the old one and no version is made. The price: such a change leaves no trace. A saved article is not touched at all then.

### Takes the place, or waits

One function decides, for feeds and pages alike:

| The shown text | The new text of the same source and site | |
|---|---|---|
| is an excerpt | is whole | takes the place |
| belongs to a saved article | has a counted change | **waits**, the reader says so |
| belongs to a saved article | has none | is not kept |
| not saved | has less than half of the length | **waits**, the reader says so |
| not saved | anything else | takes the place, the old one becomes a version |

- "Show the newest" swaps the two. The text that was saved stays as a version, marked as saved. Of a saved article, the new one is then the saved one.
- When an article is no longer saved, its newest text takes the place, unless it is much shorter.
- Several texts can wait. The line names the newest.
- Texts of another site follow the rules of merging, as today.

**This makes the rules for saved stories simpler.** They exist because a replaced text was lost. In Task 4:

| Goes | Stays |
|---|---|
| `keeps_saved_page` with its lengths, `replacement` and `is_same_text` | `Use`, `is_same_host`, `leads_to_page`: whose text may stand under whose name |
| `covers_feed`, which calls a whole text an excerpt | Counting the page as loaded for the newest entry (`keep_page`), now for each text that waits |
| `keep_longer_text`, which gives an old text a new title | `is_much_shorter`, now asked in one place |
| The lengths in `choose` and `shown_length`: a saved story simply keeps the member that it shows, as long as that is in the story | `holds_saved_text` and `has_left_its_page`: an article that leaves takes its text along, with or without history |

It also ends a price that `docs/decisions.md` names: a saved article whose feed gives only excerpts can load the changed page again, because the new one waits.

### Limits

**[call]** For each article and source: 30 versions and 3 MB compressed, not counting protected ones.

- **Protected:** the first one, each one that the user read, and each one that was saved. "Read" means that the user opened the article while it was shown. A text that changes under an open article is not read by that, or a feed could make protected versions all night.
- **Which go:** above a limit, the unprotected one that stood for the shortest time before the next one, until it fits. A text can come back: then its longest time counts, or a feed could bring it back for a minute to push it out. One that is over the limit by itself goes first, so that no other has to go for it. (This said "the shortest time to the one before it". Then a correction made minutes after the first text went before the quick changes of an attacker, though it had stood for a week.) The newest one never goes, because it can be a text that waits and that nothing else has any more. The same for the one that was written last, which is another one when the clock was set back. So it may come on top of the limits. A feed that changes at each refresh thins out itself, and a text that stood for a week stays.
- **The same text again** (a feed that switches between two) is kept once, by its hash.
- **Bytes of versions count** in the 50 MB of a feed in 24 hours and in the 2 GB of all, with their compressed size. Above that, versions of the feed that are not protected go before a new text is left out, first those of the article that has the most. Protected ones never keep an article from being updated, unless they alone take 50 MB in a day: a feed could otherwise fill the disk with huge first texts. So a feed can add at most 100 MB in a day, half of it protected versions. Without versions, a feed at its limit behaves as before.
- **Feeds of up to 30 MB** change none of these numbers, but such a feed reaches them sooner. If it changes most of its texts, the second time in a day can already be over the 50 MB, with or without versions, and then its new texts are left out until the next day. Its old versions go before that. What stays of it are the first texts and what the user read or saved. A single text of over 3 MB compressed is kept only as the first, the newest, or a read or saved one.
- **Old articles:** there is no clean-up of articles, the design says "blocks and text forever". Versions live as long as their article (`ON DELETE CASCADE`). A later clean-up has to leave articles with protected versions alone, beyond the first.
- Pictures of earlier versions follow the usual 30 days, and are fetched only when somebody opens that version.

## Comparing

In core, on a blocking thread, after the lock of the store is given back.

1. **Lines:** unchanged ones are found first, with Myers' method.
2. **Words:** between two unchanged lines, removed and added lines of the same kind are paired in order when they share at least a third of their words. Those are compared by words. The others are removed or added as a whole. A paragraph, item or quote that was split or joined is compared with all its parts.
3. **A limit of steps for the whole comparison: 20 million.** Not a time, so that the result is the same on each computer and can be tested. When it is used up, the lines that are left are shown whole. If not even the lines can be compared, or if less than a tenth is common, the answer is "too little in common", and one reads each version.

| Hostile pair | Without a limit for the whole | With 20 million steps |
|---|---|---|
| 2,000 lines of 400 words, all different | 7.8 s | 0.21 s |
| 50,000 lines of 12 words | 0.6 s | 0.26 s |
| 400 lines of 2,000 words | not measured | 0.22 s |
| One line of 800,000 words | 0.06 s | under 0.01 s |

A real article of 2,000 words with 5% changed takes 0.5 ms.

**No crate.** `similar` 3.3.0 (Apache-2.0, no dependencies) would be allowed, but it is limited only by a clock, and then gives another result on a slow computer. What is needed is about 60 lines. The version for the measurement was equal to the exact method in 3,000 random cases, and Task 3 keeps that test.

The answer has words and kinds of lines, never HTML, links or pictures. At most 20,000 pieces go to the UI; after that, changed lines are whole.

Found while building Task 3:
- **A third and a tenth are counted in characters,** or "the" would say as much as "harbour". The tenth is of the shorter text, so a text that was cut or continued is still compared.
- **About 2.5 MB of changed text** is the most that is compared by words. Above that its lines are whole. To read both texts costs no steps.
- **What nobody sees but `is_new_version` counts is written as text,** such as `ad<U+200B>min`: control characters, and in code every invisible sign. Otherwise the reader would say "Text updated" and show no change. Each becomes eight characters, so a text with more than 10,000 of them is `TooDifferent`.
- **A line whose words are the same can still mislead.** It says when its link leads to another site or mail address, when something became superscript or subscript or no longer is, and when a row of code begins further left or right. Such a change alone makes no new version. In a line whose words changed too, only the link is said, or any small change of words could hide it. All words of the old link or of the new one have to be among those that stayed. That is looked up before nearby changes are joined to a phrase, because a short link between two changes, such as "here", is then shown as removed and added. What stays untold: a link whose own words changed ("the site of the bank" to "the page of the bank"), because it can be another link, and a link in a line that has too little in common and is shown as a whole other line.
- Pictures, the inside spaces of code, a link that was only added or removed, and another page of the same site are not told. So another owner on a shared host such as github.com is not told either.

## In the reader

Variant A. Nothing is there for an article with one version.

| When | What one sees |
|---|---|
| The text was updated | Under the date: "Text updated 28 December, 14:10", "See what changed", "3 versions" |
| "3 versions" | A menu with the newest first: time, and "Newest", "First", "You read this one", "You saved this one" |
| An old version is open | A bar: "This is the version of 27 December, 09:12.", "Compare with the newest", "Back to the newest" |
| Comparing | A bar with both times, what removed and added look like, "1 of 5", previous, next, "Close comparison" |
| A newer one waits | A line with a thin rule above it, "See what changed" and "Show the newest" |

- **"See what changed" compares the shown text with the last one that the user read,** or else with the one before it. When one waits, it compares the shown one with that.
- Removed words are struck out, added ones underlined, and at the side stand −, + or ±. Colour comes third. Contrast in the mockup is at least 6.6 to 1 for both in all themes.
- For screen readers: `<del>` and `<ins>`, with "Removed:", "Added:" and "end" in hidden text, because many do not say these elements. Each change is a group named "Change 1 of 5". Next and previous move the focus there. Opening an old version is announced once.
- Three or more unchanged paragraphs in a row fold into a button, "3 paragraphs without changes", except for one beside each change.
- Escape closes the menu, then the comparison or the old version, then the article. The place in the text is kept when one comes back.
- An old version has no "Save", "Done" or full page: these belong to the article. Its links open, and its pictures load.
- At 640 by 480 the bar takes two rows. Nothing scrolls sideways but code and tables.
- Times are local, with the year when it is not this one.

### Texts

| Key | en | es | pt |
|---|---|---|---|
| `versions.updated` | Text updated {{date}} | Texto actualizado el {{date}} | Texto atualizado em {{date}} |
| `versions.see` | See what changed | Ver qué cambió | Ver o que mudou |
| `versions.count_one` / `_other` | {{count, number}} version / versions | versión / versiones | versão / versões |
| `versions.title` | Versions of this article | Versiones de este artículo | Versões deste artigo |
| `versions.newest` | Newest | La más nueva | A mais nova |
| `versions.first` | First | La primera | A primeira |
| `versions.read` | You read this one | Leíste esta | Você leu esta |
| `versions.saved` | You saved this one | Guardaste esta | Você salvou esta |
| `versions.from_feed` | From the feed | De la fuente | Da fonte |
| `versions.from_page` | From the page | De la página | Da página |
| `versions.old` | This is the version of {{date}}. | Esta es la versión del {{date}}. | Esta é a versão de {{date}}. |
| `versions.compare` | Compare with the newest | Comparar con la más nueva | Comparar com a mais nova |
| `versions.back` | Back to the newest | Volver a la más nueva | Voltar à mais nova |
| `versions.back_to_shown` | Back to the article | Volver al artículo | Voltar ao artigo |
| `versions.comparing` | What changed from {{from}} to {{to}} | Qué cambió del {{from}} al {{to}} | O que mudou de {{from}} para {{to}} |
| `versions.removed` | Removed | Quitado | Removido |
| `versions.added` | Added | Agregado | Adicionado |
| `versions.end` | end | fin | fim |
| `versions.change` | Change {{at}} of {{count}} | Cambio {{at}} de {{count}} | Mudança {{at}} de {{count}} |
| `commands.names.next_change` | Next change | Cambio siguiente | Próxima mudança |
| `commands.names.previous_change` | Previous change | Cambio anterior | Mudança anterior |
| `versions.same_one` / `_other` | {{count, number}} paragraph / paragraphs without changes | párrafo / párrafos sin cambios | parágrafo / parágrafos sem mudanças |
| `versions.close` | Close comparison | Cerrar la comparación | Fechar a comparação |
| `versions.newer_than_saved` | There is a newer version, from {{date}}. You see the one you saved. | Hay una versión más nueva, del {{date}}. Ves la que guardaste. | Há uma versão mais nova, de {{date}}. Você vê a que salvou. |
| `versions.newer_is_short` | The newest version, from {{date}}, has much less text. You see the fuller one before it. | La versión más nueva, del {{date}}, tiene mucho menos texto. Ves la anterior, que es más completa. | A versão mais nova, de {{date}}, tem muito menos texto. Você vê a anterior, que é mais completa. |
| `versions.show_newest` | Show the newest | Mostrar la más nueva | Mostrar a mais nova |
| `versions.too_different` | These two versions have too little in common to compare them word by word. You can read each of them. | Estas dos versiones tienen muy poco en común para compararlas palabra por palabra. Puedes leer cada una. | Estas duas versões têm muito pouco em comum para comparar palavra por palavra. Você pode ler cada uma. |

"Compare with the newest" and "Back to the newest" are for an article that shows its newest text. When one waits, the bar says "Back to the article".

## The rest of the app

| | |
|---|---|
| **Stories of several feeds** | The history is that of the article that is shown. Each member keeps its own, and it goes along when a story splits or gets another lead. The marks for read and saved belong to a version, so they need no move |
| **Podcasts** | Notes are text like any other. A new address of the sound is no version, and a sound that is saved keeps the file that it has |
| **Search and lists** | Only the shown text, so also the saved one of a saved article. A word that was removed no longer finds the article |
| **Read and done** | Stay as they are after an update. No return to Home, no change of place in lists |
| **Private feeds** | The same. Addresses of versions go through the same function as today, without the login. Texts and addresses are never logged |
| **Removing a feed** | Its articles stay as today, and so do their versions |
| **Sync, later** | Versions are facts about articles, so each device keeps its own. The marks are facts about the user. IDs differ between devices, the hash does not, so a mark can travel as address of the article and hash |
| **AI, later** | Labels, summaries and translations are made for one text and name its hash. After an update the old result stays, marked as older, and a new one counts in the monthly cap. An article that changes all the time must not spend: at most one automatic run a day for each |

## Open choices

| Choice | Taken **[call]** | Otherwise |
|---|---|---|
| A change of only the author | No version | None was seen in the measurement. The old versions still have their authors |
| Half of the length | As today's rule | Confirmed by the owner: question 2 |
| Pairing lines from a third of common words | One third | Task 3 looks at the real pairs of the measurement and may change it |
| When the first text was seen, for articles from before | `article.first_seen` | For a text that was replaced before Part A, the first one is lost, and "First" means the first that is kept |

## Global constraints

- Those of `AGENTS.md`. SQL only in `store`, with parameters. Core knows nothing about Tauri.
- Part A changes nothing that one can see.
- Facts about the user are in `article_version_state`, apart from the text.
- No version is ever shown under a site that it did not come from.
- No error in a version may hide the article. A damaged one is left out of the list and logged without its text.
- A released migration never changes.

## Review focus

1. Can a text of one site get into the history of another, also after a merge, a split, a new link, or a page that redirects?
2. Is there a way in which a text that the user saved or read is dropped or replaced?
3. What can a feed fill, spend or slow down with a new text at each refresh?
4. Do Tasks 2 and 4 keep the tests of saved stories in `crates/core/tests/merge.rs`? A test changes only where the owner's answers change the behaviour, and the commit says which.

## Order and ownership

```
1d Task 1 ──────────> 2 ──> 4 ──> 5 ──┐
              1 ──┬──/                ├──> 6 ──> 7
                  └──> 3 ─────────────┘
```

| Task | Owns | Together with Discover? |
|---|---|---|
| 1 What counts | new `crates/core/src/changes.rs` | Yes, at any time |
| 2 Keep versions | new `store/versions.rs` and `store/sql/013_versions.sql`; `store/articles.rs`, `store/states.rs`, `store/migrations.rs` | Yes, except for the number of the migration. After 1d Task 1. **Not** beside Task 1 of images, which changes `store/articles.rs` too |
| 3 Compare | `changes.rs` | Yes |
| 4 What is shown | `store/{versions,articles,merge,states}.rs`, `pipeline/page.rs` | Yes. Not beside images Task 1 |
| 5 Commands | `desktop/src/{backend,commands}.rs`, the generated types | One at a time with other tasks that add commands |
| 6 Reader | `ui/src/reader/`, the translation files | After 1d Task 7. The translation files are shared: merge often |
| 7 The whole app | docs, and what is found | Alone |

**The migration** is 013, after Discover (012). Part A lands before Task 1 of images, whose migration becomes 014. Migrations have no gaps.

## Contracts

The tables are in `crates/core/src/store/sql/013_versions.sql`. Building Task 2 added to what was planned here:

- `article_content_state`: whether the user read or saved the text that is **shown**. Only replaced texts had a place for that, and the times of the article do not tell it: joining a story takes "read" back, and a page is loaded after the article was opened. The marks go along when the text becomes a version. `next_read_at` there is for the one page that opening an article loads.
- `article_content.seen_at` is empty for texts from before, because filling it wrote the whole library again. `versions::seen_at` is the one place that reads it, and Part B uses that too.
- `article_version.last_seen_at`: when a text came back. The newest one has the latest, and **one that waits is one with a later time than `seen_at` of the shown text**. `stood` is the longest time that a text stood, for "Which go".
- `article_content.is_covered`: whether a text is whole and only called an excerpt because a saved page stays before it (`covers_feed`). `article_version.is_excerpt` has what the feed said.
- `recent_content.kept_bytes` and `loose_bytes`: what the versions of a day take, protected and not.
- `article_version.was_shown`: whether the text was once the one that the reader could show. Otherwise it only waited: it was refused, much shorter, or behind a saved page. An excerpt beside its page counts as shown. A version is marked when another text takes its place, so one that is shown now can still say "only waited".
- `feed.new_owner_at`: when the user chose "Follow it anyway", or added the address of a stopped feed again.
- `article_content.text_of`: today's rule for a cut text shows the longer one under the title of the new one. That mixture is never kept. Both texts are kept whole instead, and this names the one whose words are shown. Task 4 ends the mixture, and no longer needs it.

```rust
// changes.rs: pure, no store, no clock.
pub struct Words<'a> { pub title: Option<&'a str>, pub blocks: &'a [Block] }
pub fn is_new_version(old: Words, new: Words) -> bool;
pub fn compare(old: Words, new: Words) -> Comparison;

pub const MAX_STEPS: u64 = 20_000_000;
pub const MAX_PIECES: usize = 20_000;

pub enum Comparison {
    Lines { lines: Vec<Line>, has_changed_words: bool },
    TooDifferent,
}
pub struct Line { pub kind: LineKind, pub pieces: Vec<Piece>, pub other: Option<OtherChange> }
pub enum OtherChange { Indent, Script, LinkSite } // the last one counts; LinkSite also beside changed words
pub enum LineKind { Title, Heading(u8), Paragraph, Item, Quote, Code, Cell, Caption }
pub struct Piece { pub how: How, pub text: String }
pub enum How { Same, Removed, Added }

// store/versions.rs
pub struct VersionInfo {
    pub id: Option<Uuid>,           // None: the one that is shown
    pub seen_at: Timestamp,
    pub source: ContentSource,
    pub is_newest: bool, pub is_first: bool, pub is_read: bool, pub is_saved: bool,
}
pub struct History {                // in Article
    pub count: usize,
    pub updated_at: Option<Timestamp>,
    pub compare_with: Option<Uuid>, // what "See what changed" takes
    pub waiting: Option<Waiting>,
}
pub struct Waiting { pub id: Uuid, pub seen_at: Timestamp, pub why: Why }
pub enum Why { Saved, Short }

impl Store {
    pub fn versions(&self, article: Uuid) -> Result<Vec<VersionInfo>, StoreError>;
    pub fn version(&self, article: Uuid, version: Uuid) -> Result<Article, StoreError>;
    pub fn show_newest(&self, article: Uuid) -> Result<(), StoreError>;
}
```

```ts
articleVersions(article: string): VersionInfo[]
openVersion(article: string, version: string): ArticleView
compareVersions(article: string, from: string | null, to: string | null): Comparison // null: the shown one
showNewest(article: string): void
// openLink and the address of a picture get an optional version.
```

Each command takes the article **and** the version. A version that is not in the history of this article is `not_found`, whether or not it exists.

## Part A: keep

### Task 1: What counts as a change

**Files:** create `crates/core/src/changes.rs`; add it to `lib.rs`.

- [x] Failing tests, one for each rule: `spaces_and_quotes_are_no_change`, `a_counter_is_no_change`, `a_line_of_links_is_no_change`, `a_new_address_of_a_picture_is_no_change`, `a_number_in_the_title_is_a_change`, `a_number_in_a_sentence_is_a_change`, `a_removed_paragraph_is_a_change`, `another_order_of_paragraphs_is_a_change`, `text_without_spaces_between_words_is_compared` (Japanese, Chinese, Thai).
- [x] `a_huge_text_is_read_once`: 5 MB of one line and of 500,000 lines, each under a second in a debug build.
- [x] Write `is_new_version`. It compares line by line and builds no difference.
- [x] `simplify`, tests, commit: `feat: tell a changed article from a changed counter`

### Task 2: Keep the text that is replaced

**Files:** create `store/versions.rs`, `store/sql/013_versions.sql`; change `store/articles.rs` (`save_one`, `save_page`, `save_version`, `count_new_content`), `store/states.rs` (`mark_read`), `store/migrations.rs`, `Cargo.toml` (`flate2`).

All of today's rules for what is shown stay. Texts that they refuse today are kept too: the page that `keeps_saved_page` refuses, and the shorter one that `keep_longer_text` drops.

- [x] Failing tests in `crates/core/tests/versions.rs`:
  - `a_replaced_text_is_kept_whole`: title, authors, tags, blocks, origin and time, for a feed and for a page
  - `an_unchanged_entry_writes_nothing`, `a_changed_counter_keeps_nothing`
  - `a_refused_page_is_kept`, `a_cut_text_is_kept`
  - `the_same_text_again_is_kept_once`
  - `a_text_that_was_read_is_marked`, `a_change_under_an_open_article_is_not_read`
  - `a_saved_text_is_marked_when_it_is_replaced`
  - `the_first_the_read_and_the_saved_stay`, `the_fastest_changes_go_first`
  - `a_feed_that_changes_each_time_stays_within_its_limits`: 2,000 saves, then the size of the table. The limits are reached after 33, and 10,000 took half a minute
  - `versions_count_in_the_limit_of_a_feed`
  - `an_error_keeps_the_old_state`: the text and its version are written in one transaction or not at all
  - `an_old_database_gets_versions`: from each released migration
- [x] Migration, and the hash in `a_released_migration_never_changes`.
- [x] `versions::keep(tx, outgoing)`, called by `save_version` before its `INSERT OR REPLACE`. The row goes in, then `thin(tx, article, source)`.
- [x] Unpacking stops at `size` and at the most that a text may have, so a damaged row cannot fill the memory.
- [x] Measure a refresh of the 48 starter feeds before and after with the example `read` or a test, and write both times here.
  - Measured without the network, with made-up entries in a release build: 48 feeds of 30 entries, about 7 KB of text each. The best of the last three runs, on a busy Mac. Nothing changed: 0.11 s before and after. Every entry changed, which no real refresh does: 1.65 s before, 1.83 s after.
  - Migration 13 took 1.7 s for 100,000 articles in a file of 1 GB, with the backup, and 4.4 s on a busy Mac.
  - 4,503 random histories against the code before: no text and no mark was lost, and all that one sees was the same. They have no address with a new owner.
  - 1,674 more after the second review, with clocks that jump, feeds that moved (433) and new owners (418). No text and no mark was lost, and in the 1,256 without new owners all that one sees was the same as before. In two with new owners a saved article showed the text of one: once through the second feed of a site (see "For Task 4"), once through an address that was added again (see "Known, and left as it is").
- [x] `simplify`, tests, commit: `feat: keep the text that a new version replaces`

**For Task 4:**
- `Store::kept_versions` gives all texts of an article, also those of other sites. The history must leave these out by their `origin`, but not those with `was_shown`: a blog that moved to its own domain keeps its texts from before. The origin is stored with each version, also when it had to be worked out, because the feed and the link can lead elsewhere later.
- `covers_feed` stores a whole text of the feed as an excerpt while a saved page is shown. `is_covered` tells that, and versions have the true value. Only of a text that was stored before migration 13 nobody knows it.
- The shown text has no hash in its row. To leave its version out of the history, work the hash out, once for each article that is opened.
- An entry from a new owner of the address no longer takes the place of the words that a saved article shows. It is kept as a version, and its link, discussion, points and sound do not count either. No page is loaded from the site of the feed for such an article, and one that was on its way waits. A page on another site is not of the new owner, and is loaded. `place` has to keep all that. A feed that only answers from another site has no new owner, and goes on correcting.
- **A second feed of the same site can bring in the text of the new owner**, when a saved story is in both and only one was followed anyway. Develop chose the same text. "A saved one goes on showing the saved text" has to cover this: test `a_second_feed_brings_no_text_of_a_new_owner`.
- **One site is not enough for the history.** A new owner answers from the same address, so `origin` is the same. A version that was first seen before `feed.new_owner_at` is from the old owner, and a later one from the new one.
- A text whose row is damaged cannot be read, so it is replaced without a version, as before.
- **After "saved" is taken away, a refused text does not show by itself** until the feed changes the entry again. It is there as a version, so `a_story_no_longer_saved_shows_its_newest_text` has to cover a text that was refused before Part B, but never show one of a new owner without a word.
- When a text comes back, its version stays, so the shown text can also be a row of `article_version`. The history must not list it twice.
- A saved text is kept also when only a counter changed, once. Today's rules replace it then. In Task 4 it is not touched any more.

## Part B: show

### Task 3: Compare two versions

**Files:** `changes.rs`.

- [x] Failing tests: `equals_the_exact_method` (3,000 random pairs), `a_changed_word_is_found_in_its_paragraph`, `a_moved_paragraph_is_removed_and_added`, `lines_of_other_kinds_are_not_paired`, `both_texts_can_be_put_together_again` (Same and Removed give the old one, Same and Added the new one), `little_in_common_is_said`.
- [x] Hostile: the four pairs of the table in "Comparing", each checked by its **count of steps**, and `at_most_20000_pieces`.
- [x] `pieces_are_plain_text`: tags are text, signs of direction are gone, and control characters are written as text.
- [x] Write `compare`. A lone space between two changes belongs to them, so that a phrase reads as one.
- [x] After the review: `strange_signs_are_never_lost` (30,000 random texts full of marks, joiners and direction signs), split and joined paragraphs, `OtherChange`, and tests of the limits and thresholds.
- [x] `simplify`, tests, commit: `feat: compare two versions of an article by words`

### Task 4: What is shown, and what waits

**Files:** `store/{versions,articles,merge,states}.rs`, `pipeline/page.rs`, `docs/decisions.md`.

Waits for the answers to questions 1 and 2.

- [x] Before changing anything, run all tests with "saved" in their name in `tests/merge.rs`, and list in the pull request which of them the answers change.
- [x] Failing tests: `a_saved_text_never_changes`, `a_newer_text_waits_beside_a_saved_one`, `an_excerpt_that_was_saved_becomes_whole`, `a_text_of_less_than_half_waits`, `show_newest_swaps_both`, `a_story_no_longer_saved_shows_its_newest_text`, `a_short_text_waits_also_after_saving_ends`, `the_changed_page_of_a_saved_article_is_loaded_and_waits`, `the_search_finds_the_shown_text`, `the_pictures_of_a_saved_text_stay`.
- [x] Failing tests for one site: `another_site_is_never_in_the_history`, for a merge, a split, a new link, a redirect to another host, and two blogs on a known shared host.
- [x] One function `place(shown, incoming, is_saved) -> Takes | Waits | Drops` with the table of "Takes the place, or waits".
- [x] Remove what "Goes" lists. It went in one commit and not in one each: `place` takes the place of all of them, and none could go before it. If one of them turns out to be needed, it stays, and this plan says why.
- [x] `History` in `Article`, in the same read as today, with one query on an index.
- [x] `simplify`, tests, commit: `feat: a newer text waits beside a saved one`

What was found while building it:

- **All that "Goes" lists is gone.** The columns `is_covered` and `text_of` are still read, because older versions of the app wrote them. Nothing writes them any more.
- **The two texts of a saved article stay as they were, so only `item` knows the newest entry.** `Article::feed_version` is that of the newest entry, and `page_outdated` compares the page with it. So a changed page is loaded once and waits. The page of another link is not asked for, except on the site of the feed: it is another page, and no newer text.
- `place` also needs to know whether both texts are of one story, one host and one owner (`Standing`). Otherwise the length says nothing.
- A short text keeps its own title and waits. The shown one keeps its title and tags too. Before, the two were mixed.
- When the site gives the shown text again, nothing waits any more, though the others came later. The time of the shown text is then that moment (`came_back`).
- When a saved story shows another article, because only an excerpt or the words of another site were saved, that text is marked as saved too.
- After "saved" is taken away, `catch_up` goes through the texts that waited, in their order, with the rules for an article that is not saved.
- The picture in the list goes with a text that is replaced by `show_newest` or `catch_up`, unless both name the same pictures.
- A text that was shown again keeps its row in `article_version`, and the history leaves it out by its hash.
- **Cost**, with 100,000 articles: a list, and a refresh in which nothing changed, take as long as before. An entry that changed takes about 0.02 ms more, of 0.7 ms. Opening an article with 20 versions takes 0.1 ms more.

After the review of Task 4:

- **An address can be sold more than once.** `feed.new_owner_at` has only the last time, so the texts of the first buyer looked like those of the family after the second one. Migration 015 keeps each time in `feed_owner`, and `had_one_owner` asks it. In a library from before, only the last time is known (`may_hide_others`), so no two texts from before it count as of one owner. `new_owner_at` stays, for the view `entry_icon`.
- **The first page is checked as well** (`is_misplaced`). Before, any host could give it. `save_page` tells whether it took the page, and `load_full` answers `OtherPage` if not, or the app would load it again and again.
- **A page that is hidden when the story is saved can come to the front later**, when another feed leaves the story. A misplaced one is put away as a version when the story is saved. The random histories found this.
- `compare_with` is the text that the user read or saved last.

For Tasks 5 and 6:

- The contracts are as above, with `Timestamp` for the times. `Article` also has `text_source`, which says whether the shown text is that of the feed or of the page: `content_source` does not. `History` is empty (`count` 0) when there is only one text.
- `version` gives an `Article` with the text, title, authors, date, tags and link of that version, and `saved`, `done` and the feeds of now. It has no sound, no comment and no history. It is `NotFound` for a damaged one, for one of another article, site or owner, and for the shown one, whose `id` in the list is `None`.
- `show_newest` does nothing when nothing waits, so a second click is harmless.
- `version` does not mark anything as read. **Task 5 needs a function in `store` for that**: `article_version_state` has the column.
- `is_newest` is the text that waits, or else the shown one. The page has the last word when it is shown, so a newer text of the feed is told only until that page was loaded again.
- `updated_at` is only about texts of the same source as the shown one, and is `None` for a saved text beside which newer ones wait, when it is the first.
- Known limit: when a whole text of the feed and its page are both stored, the history has the versions of both, but the text of the other source that is stored now is not in the list.

### Task 5: Commands

**Files:** `crates/desktop/src/{backend,commands,images,versions,view}.rs`, `store/versions.rs`, the generated types, `ui/src/api`.

- [x] Failing tests: `a_version_of_another_article_is_not_found`, `a_version_of_another_site_is_not_found`, `links_of_an_old_version_open`, `pictures_of_an_old_version_load_only_when_it_is_open`, `a_link_that_is_in_no_version_is_refused`, `comparing_does_not_hold_the_store`.
- [x] The list and `History` read the rows without `content`. `Store::kept_versions` unpacks every text at once, up to 200 MB each, so it is only for tests.
- [x] The four commands. `compareVersions` reads under the lock and compares on a blocking thread. A second call stops waiting for the first one.
- [x] The types of `changes.rs` have `Serialize` and `ts`.
- [x] `openVersion` marks the version as read. It does not mark the article.
- [x] `UPDATE_TYPES=1`, `simplify`, tests, commit: `feat: commands for the versions of an article`

What was found while building it, also for Task 6:

- `ArticleView` has `history`, and `version`: the ID of an old version, or `null` for what the article shows. Pass it to `openLink` and `imageAddress`, or a link is refused and a picture stays empty.
- **`url` of an old version is that of the article now,** and so is what "Open original" opens. Some feeds give the address of the episode as that of the page, with a token. Once it changed, nobody can tell that the old link was one.
- An old version has no sound: `episode` is `null` and `media` is empty, also when its text has blocks with sound.
- **Two texts are compared as their sources gave them** (`Store::texts_to_compare`). The reader can show a page under the title of its feed, and an earlier text of that page then seemed to have another title.
- One comparison runs at a time, and only the last call waits. An earlier one answers `unknown` at once, so the reader must not show that as an error. One that runs goes on to its end, because nothing can stop it, and the next one begins then.
- To open a version makes it the last one that was read, so "See what changed" compares with it from then on.
- Nothing asks for a picture of an old version but the reader that shows it. It is then kept like any other: 30 days, or as long as the article is saved.
- `versionedArticles` in `ui/src/api/sample-versions.ts` has an article for each case. They are in the browser, but not in `createSampleApi()` without arguments, because one of them is saved.

### Task 6: The reader

**Files:** create `ui/src/reader/{Versions,Comparison}.tsx`, `useVersions.ts`, `changes.ts` and `looks.ts` with tests; change `Reader.tsx`, `Article.tsx`, the three translation files, the colours of the themes.

Follow the mockup, variant A.

What the comparison gives:
- `Same` has the words of the **new** text. Kinds of quotes and dashes, and spaces, are no change. Capitals and marks are one.
- A piece has the space **before** it: `cost`, removed ` 5`, added ` 7`. The first piece of a line has none.
- When a paragraph was split or joined, the lines are those of the new text, also for the removed words.
- `has_changed_words: false`: write "The words are the same." instead of an empty comparison. `other` of a line needs one short phrase for each kind, in the three languages. `LinkSite` also comes with changed words, and is also said for a mail address. `Script` needs a mild phrase: it also comes when "1st" gets a raised "st".
- `TooDifferent` also comes for more than 20,000 lines, which can have much in common. Its text should be true for both.
- A line break inside a paragraph is a space. Each row of code is a line, with four spaces for a tab.

- [x] Failing tests: `nothing for one version`, `the line, the menu and its notes`, `an old version has a bar and no Save`, `a waiting version has a line with its reason`, `Show the newest`, `next and previous move the focus and stop at the ends`, `unchanged paragraphs fold and unfold`, `Escape closes one thing at a time`, `too little in common`, `the same words`, `what else changed in a line`, `the place in the text is kept`.
- [x] For screen readers: the names of the groups, the hidden words, and that `<del>` and `<ins>` have text on both sides.
- [x] `a text with tags in a comparison is shown as text`.
- [x] An article that changes while a comparison is open does not move it. The line appears after closing.
- [x] Contrast of at least 4.5 to 1 for removed, added and quiet text in each theme, as a test on the colours.
- [x] Look at 640 by 480 in Spanish, and with the largest letters.
- [x] `simplify`, tests, commit: `feat: see what changed in an article`

What differs from the mockup and the texts above, and what was found:

- While a newer version waits, "2 versions" stands in its line too. Otherwise nobody could read the one that waits, or an earlier one.
- The menu has no "See what changed", because it stands right beside it. "You read this one" is not said of the shown version.
- New texts: `at`, `same_words`, `link_site`, `script`, `indent` and `failed`. `too_different` is also true for a text that is too long.
- Rows of code that changed one after the other are one change.
- **After an old version was opened, the reader asks for the article again.** Rust announces nothing then, and "See what changed" would go on comparing with the version from before.
- **A saved text of a page is never called "the text from the feed"** when its page fails later: Rust answers `Missing::Update` for it.

After the review of Tasks 5 and 6:

- **Nothing happens to an article while an old version or a comparison is in its place.** S, E and O do nothing, the menu of commands shows them as not possible, and the toolbar has no Save, Open original and Done, also not in a comparison. The reader tells `useSelection` (`otherText`), and the commands ask there. What does not change the article goes on: J and K go to another one, Enter gives the focus to the reader, Z takes back what was done before, and "Mark all as done" is about the list.
- **N goes to the next change, Shift+N to the previous one.** Both are commands, so that the menu shows them.
- The scroll padding is measured, because the bar can have three rows. The buttons of the toolbar take a second row where there is no room.
- An open menu loads its list again when the article changes. When the line is gone or stands elsewhere, the focus goes to the reader.

### Task 7: The whole app

- [x] A test in the desktop crate with a local server: a feed gives a text, then a corrected one, then a cut one. Not saved: the corrected one is shown, and a line tells of the cut one. Saved after the first: the first is shown, and the newest waits.
- [x] Design: sections 6, 7, 8 and 11. `docs/glossary.md`: "Version", "Newer text that waits". `docs/roadmap.md`: tick it.
- [ ] `docs/security.md`, once the owner has approved the text: see below.
- [ ] After a week of the owner's use, count versions for each article and their size, without texts or names, and correct the limits if they are far off.
- [ ] **Five minutes for the owner:** open an article of a news site that says "Text updated". See what changed, go through the changes with the keyboard. Open the first version, follow a link, go back. Save an article, wait for an update, look at the line, choose "Show the newest". Do one of these in the dark theme and in a small window.

What the test of the whole found, on 2026-12-29. No fault in the app was found, so only the test and the documents are new.

- **Weeks in a trial:** 24 made-up articles on a local server, two refreshes a day for up to 17 days, and libraries that dev.687 and dev.714 made and this version went on with. Texts changed once, all the time, back and forth, or were cut; feeds gave the short and the whole text in turn; stories were merged, and feeds removed and brought back. After each refresh, every text that was read or saved was still in the history, and no text of another site was.
- **"Text updated" comes at each refresh** when a feed goes back and forth between two titles or texts, also for one that the user has read, and when a sentence has only a new time, such as "Last updated at 14:10.". Both follow from the rules above.
- **A feed that gives the whole text and an excerpt in turn** says each second time that the newest version has much less text.
- **Real feeds:** 40 of the catalogue, asked three times within 75 minutes, at night. After 14 minutes 0 of 734 entries that came again had changed, and an hour later 1 of 827, without a new version. So there was no real comparison to look at. None of the 1,353 texts had a short line that says "updated" with a time.
- **100,000 articles** of about 6.5 KB, each with one earlier version: 2.0 GB instead of 1.6 GB, of which the versions are 210 MB. Home takes 10 ms, the list of a feed 4 ms, to open an article 0.05 ms, the list of versions 0.06 ms, a comparison 0.3 ms. A refresh of 200 entries takes 16 ms without changes and 0.28 s when all changed. To change all 100,000 took 6.5 minutes. A look into it found nearly all of the time in the index of the search.
- **The limits hold:** after 400 changes of one article 32 versions were left, the 30 with the first and the newest. After 60 changes of a text of about 1 MB, 22 versions with 3.1 MB were left. The slowest change took 76 ms.
- **Looks:** 396 pictures in WebKit, with both layouts, three sizes down to 640 by 480 with the largest letters, three languages, light and dark. Nothing went over the edge. In a narrow pane a long word of a title could break before its last letter, and on the background "night" in a light app the menu of versions was white: both were repaired later.

## What an attacker could try

| Attempt | What happens |
|---|---|
| A new text at each refresh, forever | At most 30 and 3 MB for an article and source, and 50 MB a day for the feed |
| Many quick changes, to push out an honest text | The fastest go first. The first one, and all that were read or saved, stay |
| Changes while an article is open overnight | They are not "read", so they are not protected |
| Emptying or cutting an article | The fuller text stays in place, and the reader says so |
| Shortening in small steps, each above half | Each step is shown, and each earlier one is a version, within the limits |
| Text that is slow to compare | 20 million steps, then lines are shown whole |
| HTML, scripts or direction marks in a text | The comparison has only words, cleaned as in the reader |
| A text of another site in a story | It is in the history of its own article only |
| A UI under foreign control asks for any version | Only those in the history of the article it names |
| Hiding a change in a line that does not count | Possible for articles that are not saved. Accepted: only links, or a short line with a number |

## What docs/security.md would need

Proposed to the coordinator as a separate text, not approved yet: one row for the threat (a site changes its text to hide something, to fill the disk, or to put a text under another name), the accepted risks (lines that do not count, quick versions that thin out, texts that a site took back), and a line under "Privacy" (versions stay on this computer and are in no export).

## Known, and left as it is

- **One paragraph of 5 MB takes more than 14 seconds to show,** in a comparison, an old version and a normal article alike. 800,000 characters take about 2 seconds.
- **A wrong clock can mix up the old and the new owner**, because `new_owner_at` is a time. With a clock that was ahead, a saved text is not corrected until that date has passed, or a new owner is not noticed. The saved text then stays as a version.
- **If the saved text was stored while the clock was ahead**, newer texts do not wait and nobody is told until that date has passed. After unsaving, the old text stays until the site changes the entry again. Nothing is lost.
- **A saved article that already shows a login page, from before the first page was checked, goes on showing it** until it is no longer saved and its page is loaded again.
- **A right page on another host with another title than its entry** does not complete a saved excerpt, such as a live page of the BBC whose link to `bbc.co.uk` ends on `bbc.com`, or one that `news.example` sends to `m.news.example`. Way out: take the article out of "saved", open it, save it again.
- **A login on another host with just the title of the entry is taken for a saved excerpt.** The real page that comes later is stored, but nothing says that it waits. It is shown after unsaving and loading again.
- **A login on the story's own host is taken for a saved excerpt** when it gets past the check for redirects. The real page then waits, and the reader says so.
- **Eight breaks that no test notices**, found by the review: the exception for pages of a new owner in `save_page`, and "a damaged page is not shown" there; in `is_misplaced`, `same_page`, the link of the article when the entry has none, the site of the feed's text, and `Use::Excerpt`; putting a page away under `Use::Excerpt`; several times of an owner in one Undo.
- **`stood` is too short when the clock was set back** while a text was shown. It can then go before others. Only for texts that nobody read or saved.
- **An address that is added again has a new owner only if its feed had stopped.** One that was removed while it worked, or that became another spelling of a feed that is followed, counts as the same blog, and its texts take the place of saved ones.

## Later

- Look at pages of saved articles for changes now and then. That asks the site without the user, so it needs its own decision.
- Compare two versions of one's choice, not only with the shown one.
- Marks for versions in sync.
