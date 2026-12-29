# feedstone v1 design

Status: approved by the owner on 2026-12-27. "feedstone" is a codename.

Decisions made by the owner are stated plainly. Choices made by the author of this document are marked **[call]** and can be changed without reopening the scope.

## 1. Intent

feedstone is an open, local-first take on daily.dev, starting on macOS. You pick topics, your own AI labels what comes in, and you get a feed built for you.

Why it exists:
- daily.dev aggregates and classifies well, but it is closed.
- Reading should not need a subscription. The owner already pays for AI tokens and wants to use them here.
- Long term, article labels could become shared, distributed metadata that benefits everyone without a company in the middle.

It is for the owner first, and developed in public under AGPL-3.0-or-later.

**v1 is done when** the owner has used it instead of daily.dev for two weeks and does not want to go back.

## 2. Goals, non-goals, anti-goals

**Goals**
- One place for every supported source, with a short priority list worth finishing.
- An excellent reading experience.
- Fully usable with no API key and no account.
- Safe by construction against hostile content.
- A core that a future server can reuse.
- Multilingual from the first screen: English, Spanish and Portuguese, with more to come.
- Portable: Windows and Linux desktop versions will follow.

**Not in v1, but prepared for**
- Server (self-hosted on a NAS, or cloud) for cross-device sync and 24x7 fetching. Logging in later must upload existing local data, including read state, not start empty.
- Auto-translation.
- Shared labels and other community features.
- More layouts.
- Plugins written by other people, starting with new sources (section 6).
- Windows and Linux.
- Highlights.
- Native OS notifications. None are implemented in v1. The first is likely "update available".

What comes later, and which sources are excluded, is in [the roadmap](../../roadmap.md).

**Anti-goals.** v1 has failed, even if it works, if:
- it needs our server, or stops being useful without AI;
- it spends tokens the user did not agree to;
- a hostile article can run code, read keys, or trigger actions;
- it contains code from Chaski or Folo.

## 3. Constraints

- v1 ships on macOS only, built to be portable (section 12). Rust, Tauri v2, shadcn. **[call]** macOS 14 or later, Apple Silicon first; React, TypeScript, Vite and Tailwind for the UI.
- Tauri 2.12.1 or later, for IPC fixes and fullscreen without private APIs.
- No code from Chaski (GPL-3.0) or Folo (AGPL-3.0). Contributors, including AI agents, must not open their source. Their READMEs and public docs are fine.
- No GPL or AGPL dependencies, unless the owner decides otherwise. This rules out `article_scraper`. MPL-2.0 is allowed for dependencies we do not modify.
- Nothing is fetched from daily.dev.

## 4. Approaches considered

**How articles reach the screen**

| Approach | Trade-off |
|---|---|
| 1. Sanitize HTML and insert it | Simplest, but one sanitizer bypass runs code inside the app |
| 2. Sandboxed frame without scripts | Contained, but shortcuts, themes and highlights get harder |
| **3. Articles as blocks, no HTML in the UI (chosen)** | Removes the class of bug. Unusual layouts are simplified |

Chosen because recent bypasses in both ammonia and Tauri show that neither layer should be the only defence. Blocks also suit typography settings, per-paragraph translation and clean AI input.

**Preparing for the server**

| Approach | Trade-off |
|---|---|
| Ignore it | Fastest now, costly rewrite later |
| **Separate core and sync-ready data (chosen)** | Small cost now, no server code |
| Build the server now | Delays daily use |

**Plugins**

| Approach | Trade-off |
|---|---|
| Add them later | Built-in sources grow private shortcuts, and opening them up means a rewrite |
| **Plugin-shaped sources now, outside plugins later (recommended)** | The contract is proven by our own sources before others depend on it |
| Full plugin system in v1 | Delays daily use, and freezes a public contract before we know it is right |

**Database:** plain SQLite was chosen over libSQL (its README points new projects to Turso Database) and Turso Database (pre-1.0, experimental full-text search, vector index still on the roadmap). sqlite-vector can be added later without moving data.

## 5. Structure

```
internet -> core: fetch -> parse -> blocks -> store (SQLite)
                                      |-> embed (local model)
                                      |-> AI worker: text in, checked data out
UI: draws blocks, calls a short list of commands
```

| Part | Responsibility | Must not |
|---|---|---|
| `crates/core` | Fetching, parsing, storage, ranking, embeddings, AI | Depend on Tauri |
| `crates/desktop` | Tauri shell: commands, menu bar, credential store, media protocol, player page (paused, section 13) | Contain business logic |
| `ui/` | Rendering and input | Reach the network, files, SQL or keys |

Core modules: `sources`, `fetch`, `extract`, `media`, `store`, `search`, `embed`, `ai`, `rank`. Only `store` contains SQL. Secrets reach core through a trait. On macOS `desktop` implements it with Keychain; other platforms and the server supply their own.

## 6. Sources

One feed engine, plus resolvers that turn a pasted link into a feed.

**Every built-in source uses the same contract that plugins will use later.** A source never touches the network, the database or keys:
1. It says which links it recognises and which settings it needs.
2. It says what to fetch.
3. Core fetches it, under all the usual limits and address rules.
4. The source turns the response into items and blocks, which core checks like any other outside content.

Outside plugins are not loaded in v1. **[call]** The plan for them:
- They run as WebAssembly in a sandbox with memory and time limits, so one plugin file works on every platform and on the server.
- Each declares the sites it needs, and the user approves the list. Core adds any credentials, only for those sites; the plugin never sees them.
- They cannot add code to the UI. Settings are declared as data and drawn by the app.
- The contract has a version number. Other plugin types, such as exporters, come after sources.

| Source | Method |
|---|---|
| RSS, Atom, JSON Feed | Direct, with auto-discovery from a page URL |
| Podcasts, Bluesky, Mastodon, GitHub releases, arXiv, Substack, Medium | Public feed derived from the link |
| Hacker News | Feed, plus one request to its public search (`hn.algolia.com`) for the points of all posts in it |
| YouTube channels | Paused by the owner, see "Later" in the roadmap. A YouTube feed that somebody pastes works as an ordinary feed |

- Podcast search by name uses Apple's public search. **[call]**
- All feeds together may add 2 GB in 24 hours, and then 250 KB each. At most 2 requests for feeds and pages at a time go to one host; images are not counted. **[call]**
- One feed may add at most 50 MB in 24 hours, counting all that is stored of its entries. What is above that comes in later, and no article is deleted. Earlier versions of its articles count too, compressed. Those that nobody read or saved go before a new text is left out. First, read and saved ones have 50 MB more. **[call]**
- feedstone notices a changed article only in what it fetches anyway: the feed at each refresh, and a page when the user opens an article whose entry has changed. A page that a site corrects without touching its feed goes unnoticed.
- Six feeds are checked at a time, and the next one starts as soon as one ends. A site that says nothing for 3 seconds gives its place to the next feed, and goes on waiting without one, up to 30 seconds in all. At most 24 wait like that, and each needs a place again before its answer is loaded. Feeds that worked the last time go first. A file with many dead sites still takes minutes, while the app stays usable. **[call]**
- A feed may have 30 MB after unpacking, and its first 500 entries are read. Those above 5 MB are read one at a time, because a hostile one takes many times its size in memory. **[call]**
- Respect ETag, Last-Modified and Retry-After. arXiv: one request per 3 seconds. **[call]**
- How often feeds are checked is a setting: "Automatic" by default, or a fixed interval, and each feed can have its own. Automatic adapts to how often a feed posts, between 15 minutes and 24 hours. A pause that a server asks for and the backoff after failures always win. The row of a feed shows only an interval that was chosen for it. Its menu says what is in use, such as "As in the app (automatic, now every 30 minutes)".
- YouTube feeds hold about 15 items and sometimes return 404, so retry before showing an error. This waits for YouTube as a source, which is paused.
- Substack's terms ban scraping, so only its feed is used; full-page fetching is off there.
- OPML import and export, with folders as deep as the file has them, up to 32 levels. This is v1's only sharing feature.
- **Private feeds** (such as paid podcasts with a token in the URL) are supported. Their URLs are treated as secrets: redacted from logs, never in shareable data, and left out of OPML exports unless the user includes them. Likely tokens are detected, and the user can mark any feed private. **[call]**
- **First run:** the user picks topics and follows the feeds that the catalogue offers for each, about two for each language that they read. No site is asked before they press Start. "See all feeds" opens Discover. The topics stay chosen, and Priority follows them: see section 9.
- **The catalogue** is a list of checked feeds by topic, in three languages, and part of the app. It changes only with an update. So do the icons of its feeds, which are in the program. A feed can have other addresses there, so that Discover knows it when it is followed through one of them. See `docs/catalogue.md`.
- **A feed stops** when its site says "gone for good" (410) on 3 different days, or when it failed in any other way on at least 10 different days over at least 30 days. A day counts only when a feed of another site worked. A feed at home never stops by itself. A stopped feed is asked about once a month, and nothing of it is removed until the user does it.
- A stopped feed comes back by itself when it has an entry that feedstone knows from before. Otherwise nothing is stored until the user chooses "Follow it anyway", because somebody else may have the address now.

Fetching continues in the menu bar after the window closes. Gaps while the Mac is off are accepted.
- Closing the window hides it, and its icon leaves the Dock. The setting "Keep running" is on at first; without it, closing ends the app. Cmd+Q always does.
- "Open at login" is off until the user turns it on, and then the app starts without a window. Only a packaged app of a channel has it.
- The app looks for feeds that are due every minute. After sleep it looks every 10 seconds for 2 minutes while feeds wait for the network. **[call]**
- A second copy of the app on the same data ends by itself.

## 7. From page to blocks

1. Fetch the feed. The item's own content becomes the first version, without last lines that repeat what the reader shows anyway: links to the item's tags, or a known phrase such as "The post X appeared first on Y". Every word of such a line has to be known, down to the name of the site and the author. Otherwise it stays.
2. If the feed only has an excerpt, fetch the full page when the item is opened or saved. A short text is complete if it has no title, links inside its sentences, or content of its own, and nothing says that it is cut. When unsure, it is an excerpt. The page is also fetched when the feed says that it left out pictures, as Cloudflare's does with a comment in the place of each. A long text without pictures is no sign of that. A per-feed option fetches always.
3. Put the parts that React sends late into the places that the page's own scripts name, without running any script. Then choose the article text with `dom_smoothie`, and then our own rules. They put back an introduction that the library lost, in its place on the page and never from text the page hides. An introduction may be written as a heading. They leave out what stands around the text, such as related links, tables of contents, forms and notes about the author. The library chooses on the whole page, and only then are these boxes taken out, so no other text can get lost. The structure of the page has to show what a box is, and names of classes only support that. Each rule has a limit, and all boxes together are at most a quarter of the text. They also remove paragraphs that are only a known junk phrase in English, Spanish or Portuguese. Losing a real sentence is worse than leaving junk. `dom_smoothie` may split or lose a paragraph with `<br><br>` in it, so in code, addresses and paragraphs outside table cells these breaks are separated before it runs. A second library, `trafilatura`, was measured and dropped: see `docs/research/phase-1a-extraction.md`.
4. Build blocks from the parts chosen in step 3, through an allowlist. This keeps code, images and tables intact. Anything unknown is reduced to its text or dropped.
5. Compare with the feed's own text, when the page is on the site that answered with the feed. A page on another site is shown alone, see Metadata. Beside an excerpt, the more complete one is kept. When the feed has the whole text without its pictures, the page is shown only if it has pictures, at least as many as the feed, and every line of the feed, whole and in the same order, because it may be an old copy. When the feed changes a whole text, that is shown until the page is loaded again. An excerpt that changes leaves the old page in place meanwhile. A page with a bot check, a block or a redirect notice and almost no other text counts as a failed extraction, and so does a file that is not a web page, or a redirect that ends on the home page, on a login page, on another site or on a page that nothing connects to the article. Posts that moved within their site are kept. **[call]**
6. Collect metadata (below) and the publisher's tags (section 9).
7. Save blocks and plain text, update the search index, queue the embedding.

The target is 80% of test pages rated good in each language. Phase 0 reached 58% overall with `dom_smoothie` alone. Phase 1a, measured more strictly, reached 70% on pages the rules were not tuned on. The cleaning of phase 1 keeps that number, and reaches 41% on 48 pages from new sites, from 31%. So the target is still missed, on purpose: losing no real text comes first. See `docs/research/phase-1-better-extraction.md`.

Blocks: paragraph, heading, list, quote, code, image with caption, table, divider, collapsible section, video, audio. Formulas are kept as text. Inline: text, strong, emphasis, code, link, line break, subscript, superscript. Each block has a stable ID within its article version, for later translation. Block format has a version number. **[call]** Signs that force the direction of what follows are not stored, because text could look like something else with them. U+202D becomes U+202A, which keeps a phone number in Hebrew or Arabic in order, and U+202E goes. An article that is stored with them loses them when its feed is read again or its page is loaded again.

When a feed is set to always load the full page and gives a whole text, the page is shown only if no line of the feed is missing on it; the last line of the feed may be cut off, as such feeds often end in the middle of a sentence. One line of the feed may be several of the page, and a short last line that only links to the article does not count. A page without any picture, video or audio replaces a feed that has one only when it ends a line that the feed cut, or has at least 100 words more, because a login wall can begin with the whole text. Pictures and videos of a feed that has no text are never replaced, and very long texts are not compared: there the feed's text stays. **[call]** The pages of Substack and Medium are never loaded, whichever feed links there. When another link turns out to lead there, its page is not used. When one of their feeds has a story, or arXiv's has one of its own papers, no page is loaded for it either. An older full page that stays while a new one fails is called an older version, not a missing article.

ammonia is not used: no HTML survives this step, so there is nothing to sanitize. **[call]**

If extraction fails or a page is paywalled, show the excerpt and a link. A page counts as paywalled only if the page itself says why its text ends: with a known notice after a text that breaks off, or by naming a locked part that it hides and that is longer than what it shows. If the text ends in a whole sentence, that part must have at least 2,000 letters, because it may be a box of offers under a complete note. So some cut articles are missed. Many sites say that an article is not free and send all of it. What the HTML of the page hides is never shown, except a part that React sends hidden and a script of the page moves into its place. Style sheets are not read, so text that only they hide is shown. For a paywalled page, the reader says that the full article is only for subscribers. When the feed has the whole text and only its pictures are missing, the reader says that instead, with the reason. "View original" always opens the default browser.

**Metadata.** Every article has one structured record: title, authors, published, updated, description, main image, language, site name, section, kind (such as article or video), canonical link, and word count. Tags are kept beside it.
- Each value records where it came from. When several places give one, the order is: article data in JSON-LD, page `meta` tags, the feed, then visible markup. **[call]**
- Values are checked. A link is not an author name, an updated date before the published date is dropped, and a published date in the future is not used for sorting. **[call]**
- An article without a title, such as a post on Mastodon or Bluesky, is named by the first words of what is shown of it, or else by what its first picture shows. The title itself stays empty. **[call]**
- Nothing of one site stands under the name of another. When the loaded page is on another site than the one that answered with the feed, and it has at least 8 words, the page is shown alone: its text, title or first words, site, author, dates, picture and tags, and nothing of the feed. It stays, and opens at its own address, also when the entry leads elsewhere, until the page of the new link is loaded. Only an entry that changes both its title and its date may be another story, and then the feed speaks again. What a saved story shows now stays, whatever its entry says and wherever that leads. A newer text waits beside it as a version, until the user shows it or takes "saved" away. Only a whole text takes the place of a saved excerpt. In an article that is not saved, a text of less than half the length waits too: it may be a login page or an excerpt that is not marked, which cannot be told from a story that the site cut on purpose. The entry whose page, whole text or episode is shown also stays in the story, because it would leave with it. Known gap: an excerpt of another site without sound goes when its own feed moves its link or lists it twice, and the story then shows what the others say. Known gaps, in which the page stays stored but may not be shown: the user changes whether the feed gets full pages, or two addresses of one feed turn out to be the same. A page with fewer than 8 words, such as a menu or "Loading…", is not used at all, and everything stays the feed's, with the feed's name. Only the place in the lists may come from a feed: when the page does not say when it was published, or when several feeds have the story, because the newest of their dates counts. So a link list shows a story by the page's own name and words once that was loaded. A feed on another host than its site, such as FeedBurner or `feeds.` before the name, is treated the same way, because nothing safe tells it from a hostile one. An entry with sound is the exception: its page on another site is neither loaded nor shown, and everything stays the feed's, so that no sound stands under the name of another site. A story of several feeds shows the page without the sound. A saved story stays with the one of the two that it showed, and the other is only hidden: `shows_sound` in `article` says which one the lists showed last. **[call]**
- What a feed says itself about a text of another site is its comment. The reader shows it in a box before the title, see Reader. It is worked out each time from what is stored, so articles from before have it too.
  - It is there only beside a whole text, and only for a feed that answered from another site than that of the story. If nobody knows where the feed's text came from, or whose it is on a known shared host, there is none.
  - When the entry leads to another page than the one that is still shown, its words are about that other page, so there is no comment until it is loaded. A saved article keeps its page, and then has none.
  - It needs words that are not on the page, in its title or in its description: a line with 8 of them, or a short sentence, also with an address after it. Four words in a row that the page has too are copied. Quotes, addresses, and paragraphs or lists with only links, do not count. A text with more than 4 copied words for each of its own is a copy with small differences. **[call]**
  - A story of several feeds shows the first comment of a feed that the user follows, and only that one. In a saved article, or when the user follows none of the feeds any more, that of a removed feed stays, unless a followed feed has one. At most 10 feeds are asked. **[call]**
  - Beside an excerpt there is none, because nobody could tell it from the rest of the article. So when the user follows a newspaper whose page does not load, as behind a paywall, the comment of a blog on that story is not shown. **[call]**
  - Search does not find its words, because a result could not say why it is there. The title that the feed gave is not shown. **[call]**
- A missing value stays empty. We never guess one, except the language, which is detected from the text when the page does not say, or disagrees clearly. **[call]**
- Dates are stored in UTC, each with a mark that says whether it is exact, meaning that the source gave a time and an offset. An exact date replaces one from a better place that is not exact only when they are less than 24 hours apart, so they can mean the same moment, and a date in visible markup never replaces one from JSON-LD or `meta` tags. A date without a time is stored as midnight UTC and shown as a plain date.
- All of it is outside content: plain text with length limits.

**Versions:** when a site changes an article, the text from before stays. A version is the text of one article from one source of one site, stored whole, and never mixed with the title of another one.
- A new version needs other words in the title or the text. Marks, addresses, authors, lines of links and counters such as "93 points" say nothing; the plan of versions has the whole rule. Then the new text takes the place of the old one without a trace, and a saved article is not touched. A number in a title, a heading, a list or a sentence counts, so "Last updated at 14:10." makes a version each time. **[call]**
- The new text is shown and the old one becomes a version, except where the newer one waits: beside a saved text, or when it has lost more than half (see above).
- The history of an article has only texts of its own site and of one owner of the feed. The text of the feed and that of the page are both in it when they are of one site. An excerpt is left out when there is a whole text, unless it is the one that waits.
- Two versions are compared in core, by lines and then by words, within a fixed number of steps, so that every computer gives the same answer. The answer has words and kinds of lines, never HTML, links or pictures. Texts with less than a tenth in common are not compared.

**Retention:** blocks and text forever. Of the versions of an article, those that always stay are the first one, each that the user read or saved, and the newest. Of the others, up to 30 or 3 MB compressed stay for each source, and those that stood for the shortest time go first. They live as long as their article, also when the site took a text back. Compressed original pages for 30 days, permanently for saved items, so they can be extracted again. Images for 30 days, permanently for saved items.

**Pictures for lists.** Rust makes a small copy of the icon of each feed and of one picture for each article, and the UI gets nothing else for a list. The plan `docs/superpowers/plans/2026-12-28-images.md` has the rules.
- Icons, and the thumbnails of the 20 newest articles of each feed and of saved ones, are fetched after a refresh and never because of what is on the screen, so sites do not learn that the user looks at them. The thumbnail of any other article is fetched when the user scrolls to it, so its site can learn that. All followed feeds get their icon by themselves, also imported ones, and while the window is closed.
- The icon is that of the site that the feed names. Podcasts, and services that many people share, have the picture that the feed names. The logo that Medium gives whoever has none does not count.
- The picture of an article is the one that its feed names, or else one of the first two in the text of the feed, or else the one that its page names. Only the head of a page is read for that, and only on the site that answered with the feed. A picture that much of a feed shares is a logo and is left out.
- A picture has at most 1 MB and 12 million pixels. No SVG and no AVIF. All thumbnails together may load 200 MB in 24 hours, and the newest articles come first. Those that are loaded because the user scrolls to them come before all others, with 400 MB of their own and at most 200 requests a minute. The UI says which cards are in view, and Rust decides.
- An icon is always square. A white drawing on a clear ground gets a dark one, because the tile of an icon is white in both themes. A picture that shows nothing on any ground is refused. **[call]**
- A feed keeps its icon while its site is down, and when its home page ends on another host, which may be a login page or a site that is for sale. Only a first icon is taken from there. It loses one that shows nothing, and one that nobody offers any more: when it names no picture, and no page may be asked. A stopped feed that is followed again, and is not known to be the same, loses its site and its icon, because its address may have another owner.

## 8. Data

SQLite through `rusqlite`, with bundled SQLite, WAL mode and FTS5.

The central rule: **facts about an article and facts about the user live in separate tables.** The first could be shared one day; the second never is without a separate opt-in.

| Group | Tables (indicative) |
|---|---|
| About articles | `feed`, `article`, `article_content`, `article_version`, `label`, `summary`, `embedding` |
| About the user | `subscription`, `folder`, `folder_feed`, `item_state`, `article_content_state`, `article_version_state`, `listening`, `feedback`, `interest`, `daily_pick`, `closed_day`, `setting` |
| Local only | `raw_page`, `image_cache`, `feed_icon`, `thumbnail`, `picture_request`, `job`, `ai_usage` |

- `article_content` holds the one text that is shown of each source, and `article_version` every other one, whole and compressed. So lists, search and merging read only the shown text, and a word that was removed no longer finds the article. Whether the user read or saved a text is stored for that text, apart from it. **[call]**
- `interest` has the topics that the user chose, and `subscription.topic` the one that they gave a feed. The topics of a feed from the catalogue are looked up there and not stored. `daily_pick` keeps with each pick why it was made, as a code and the ID of a topic, and the feed whose turn it was. `closed_day` says whether a day may still take picks. No labels of articles are stored yet.
- `label`, `summary` and `embedding` record the model, prompt version and time. Summaries are keyed by language. Translations will use the same pattern and stay private, because a full translation is a copy of someone's work.
- Icons and thumbnails are files named after the SHA-256 of what is in them. `article.pictures_of` says whose pictures may stand beside title and site, and is written together with those, so that no picture of one site stands under the name of another. Thumbnails stay for 30 days, and always for saved articles and the 20 newest of each feed. `picture_request` counts requests and bytes for the limits of a day. It has only hosts, because an address may hold a token.
- **Merging:** items that link to the same page are shown as one article, listing every source. Hacker News items merge into the page they link to.
  - Each feed keeps its own article. Those that lead to the same page form a group, and the oldest one stands for it. The first page of a site joins nothing, and neither do several articles of one feed with the same link, such as episodes of a podcast.
  - The match uses the item's link after redirects and removal of tracking parameters. A page's own canonical tag counts only within the same site, so nobody can claim another site's article. A link to a part of a page, such as one comment, joins nothing. **[call]**
  - Content comes from the page itself, or from a feed on the same site. Another site's feed text never replaces it, and is shown only as an excerpt while there is nothing better. A page without words is nothing better. A saved article takes a page of another host only when its entry links to that host, its feed answers from there by now, or the page has the title of the entry: a login is not what the user waits for. A saved story goes on showing the article that it shows, unless that has only an excerpt or the words of another site. What counts is the site that answered, never what a feed says about itself. On known hosts that many people share, such as GitLab, and under `/~name`, only the pages of the same owner are the same site. **[call]**
  - When the link of an article in a group changes, the others go with it only if the story's own site says so, or if they have the same link and its page was loaded. Otherwise it leaves alone: a feed could edit its link to join the stories of two other sites. A page counts only for the link that it was loaded for. The entry whose text a saved story shows does not leave it, also not when its feed lists the link twice. **[call]**
  - What the user did stays with the story. An article that leaves it takes nothing along. "Read" and "done" pass from an article to a story only when what the user finished already belonged there: it led there without an edit since, or the address of its feed is on the site of the story, and that site answered. Who answers now is not enough, because any feed can redirect to that of a newspaper. In doubt the story stays open, and gets no place in Priority either. "Saved" may always pass or stay. Otherwise finished entries of a hostile feed could close stories that nobody opened. **[call]**
  - Accepted: an entry that was never edited, and whose link redirects to a story only after the user finished it, still closes that story when its page is loaded. A page loads only for an article that the user opens, so this is at most one story for each. **[call]**
  - Accepted: a finished story comes back as unread when its feed was followed at an old domain, answers from a new one, and changes the link of a story that another feed has too. The address that the user follows is then not on the site of the story. This is the safe side. **[call]**
  - An article that was older than 7 days when its feed was added, or has no date in the first answer of that feed, is old: it counts as read and is no news. The newest one of a new feed always counts as news. **[call]**
  - Read, done, saved and feedback belong to the merged article. When two merge later, any "saved" or "done" is kept. Unsubscribing keeps saved articles. **[call]**
- Sync readiness: user tables have UUIDv7 IDs, an update time, a device ID, and deletions kept as markers. Articles are identified across devices by their normalized link, or by a hash of feed and item ID when there is none. No sync code in v1. **[call]**
- To sync later: subscriptions, folders, read and saved state, highlights once they exist, settings, AI results. Never API keys. One person per account.
- Database migrations run in a transaction after an automatic backup. Two backups are kept: the one just made and the highest other one. **[call]**

**Search:** full-text in v1 behind an interface. It uses the trigram tokenizer so Japanese and Chinese work, with a slower fallback for terms under three characters, which must be whole words and stop after 2 seconds. Results are newest first. **[call]** Vectors are stored as BLOBs in a normal table and scanned straight from SQLite in Rust. Measured at 40 ms for 100,000 articles with 384 dimensions. Storing them as 8-bit integers is faster and smaller, but its scale must first be chosen from real vectors.

While old articles wait to be indexed, a search can answer with empty pages that have a next one. The screen asks for the next one by itself and says "Still searching". It says that nothing was found only after the last page. A new text or leaving the screen ends it, and coming back goes on. News that arrives meanwhile is loaded once at its end, because a search that began again each time would never get there.

## 9. Labels and ranking

**Topics today.** Without a key, a model or a download, an article has the topics of its feed. They come from the catalogue, which knows a feed only by its address, or from the user, who can give a feed one topic or "None". What the user gave goes first. When the address may have another owner, both end, until the user gives a topic again. The words and tags of an article and the name of its feed never set one. The limit: all articles of a feed count the same.

**Labels.** A fixed topic list ships with the app and drives the feed. The AI must choose topics from it. It may also add free-form tags for detail. Topics are language-independent, so a Japanese post about Rust gets "Rust".

**Publisher tags.** Many feeds and pages already tag their articles. We store those tags as facts about the article, marked as coming from the publisher.
- They come from feed categories, `article:tag`, article keywords in JSON-LD, and `rel="tag"` links. The page header's `keywords` are skipped, because they often describe the whole site. **[call]**
- A tag on more than half of a feed's recent items is treated as site-wide: stored, but not shown or used. This needs at least 10 items. **[call]**
- They are outside content: plain text, at most 10 per article and 40 characters each, compared ignoring case and accents. **[call]**
- In phase 1 they appear in the reader, can be searched, and match keywords marked important. In phase 2 they are also a hint for the embedding and the AI. They never set a topic by themselves. **[call]**

**Embeddings.** Not built yet, and only if they measure well: see the plan of phase 2a. A local multilingual model, on by default with a switch to turn it off. It costs no tokens and sends no text anywhere. The model is downloaded once and checked against a pinned hash. It is multilingual MiniLM (384 dimensions), given only the title and excerpt, cut to 128 tokens, in small batches. It is loaded only while there is work.

**Ranking is computed by our code, never by the AI.** Today it knows important feeds and chosen topics, and has no points or weights:
- The two sides take turns, half and half while both have articles, and important feeds go first when equal. On each side the place goes to the feed with the fewest today, then to the chosen topic with the fewest, then to articles of the last 24 hours, and then to the feed that was picked longest ago. So a feed that posts more gets no more turns while others have articles.
- Picked are articles of the last 3 days that were never picked and are not done. When these run out, older ones of important feeds follow, newest first. "Show more" follows the same rule and counts from zero.
- A topic of the first level includes all below it. A story in several feeds stands for a chosen topic of the feed that is shown, or else of the oldest other followed one that has it. Its date is the earlier one of "published" and "first seen".
- The reason names the topic that the user chose, or says that the feed is important.
- Without chosen topics, the newest articles of important feeds are picked, and nobody takes turns.

What follows is for later parts of phase 2. Inputs: chosen topics, interests in the user's own words, thumbs up and down, similarity to liked items, feeds and keywords marked important, freshness, and a small boost from Hacker News points. Topics count for more than points.
- The user's interest text is embedded locally. With a key, AI may also turn it into topic weights, in a call that contains no article text. **[call]**
- Each priority item shows a short reason built by our code from the strongest inputs, such as "Matches Rust, async".
- With no key, topics come from similarity to each topic's description, above a confidence level to be measured in phase 2. With embeddings off too, important feeds and keywords decide. **[call]**

v1 has no "people like you" matching, because that needs other people's data.

## 10. AI

**Providers:** Anthropic, OpenAI, OpenRouter, and any OpenAI-compatible URL, which covers Ollama and LM Studio. OpenAI also with a ChatGPT plan instead of a key. How they are connected, asked and limited is in the [design of the AI framework](2026-12-29-ai-framework-design.md). The user picks a model per job: labelling, summaries, digest.

| Job | When it runs |
|---|---|
| Labels | Automatically on new items, from title and excerpt |
| Summary | On request, or automatically per feed if turned on |
| Digest | On request, or daily if turned on |

- **Digest:** a briefing at the top of Home covering the last 24 hours, with 5 to 8 points grouped by topic. It draws on new articles in the user's topics. The AI returns article IDs, which our code checks and turns into links. The provider can infer which topics the user follows, but never receives ratings, reading history or written interests.
- Summaries and digests are written in the app's language by default, with a setting to change it. **[call]**
- All automatic AI is off until the user enables it.
- A monthly cap and a visible usage counter. Automatic work stops at the cap; manual requests ask first. Where a model's price is unknown, the cap is in tokens. **[call]**
- Results are stored and never paid for twice.
- Chat with articles is not in v1; it belongs with questions across the library. **[call]**

## 11. Interface

Modern and minimal, in the spirit of Linear. Light and dark. Everything reachable by keyboard, plus a command menu.

**Home** has two parts:
- **Priority** is a daily set of up to 10 picks. When they are done, you are done. "Show more" adds extra picks on request. Items stay for up to 3 days, opened or not, then move to Everything else.
- **Everything else** is newest first, with no obligation to clear it. Done items leave both lists and stay findable through search.

The daily set is stored, not recalculated on every refresh. For everybody, a day starts only when Home is seen: not while the window is closed, and not behind Settings, Feeds, Discover or another screen. The set then fills up to 10, until the first refresh of that day has ended. One without a network does not count. **[call]**

With chosen topics, the set may change once a day, when the first refresh after opening Home ends, because the news of the morning would find no place otherwise. What is left from earlier days stays, and so does what was opened, saved or finished. Nothing changes after "Show more", nor when a refresh had ended in the 5 minutes before Home was opened.

Topics can be chosen at any time, one after the other, and each is stored at once. A new one opens the day again, but its free places fill only when the user sees Home again, so that a wrong click costs nothing, and a refresh that ends meanwhile waits for that too. When there is no free place, "Show more" and the next picks follow the topics.

**Your topics** are in Settings: the list in two levels, with the number of the user's feeds for each. A chosen topic without feeds leads to Discover. Topics that at least two followed feeds have are suggested, up to six. Below stands how many feeds have a topic, and a button shows the others on the Feeds screen. Feeds with "None" are not among those: they are counted apart, because the user chose that. The menu of a feed has its topic: "Automatic" with what the catalogue says, "None", or one of the list. The reader shows the topics of the feed beside the tags of the article.

**Folders** hold feeds and other folders. A feed is subscribed once and may stand in several. The tree of folders and feeds stands in the sidebar, under Home, Saved and Search, with its own scrolling, so that Settings is always visible. A window with only icons there has it on the Feeds screen. Discover stands under Search. Choosing a folder or a feed opens its list, newest first and without what is done, in the chosen layout. Esc goes from an article to its list, and from there to Home. "Mark all as done" works on such a list, with Undo. What came into the list on the screen after it was loaded stays. Closed folders stay closed after a restart, and the menu of a folder closes or opens all. A new folder at the top level comes first. While a folder or feed has the focus, E, S and O do nothing; J and K go on to the articles. They also do nothing while an old version of the article, or what changed in it, is on the screen.

**Old articles.** What the first answer of a new feed brings is no news when it was published more than 7 days before the user added the feed, or has no date: it does not count as unread and is not in Home, but stays in the list of its feed. The newest article of that answer is always news, and so is everything that comes later. A story in a group is old only when it is for all its feeds. Articles from before this was stored are all news.

**Discover** shows the feeds of the catalogue by topic, for the languages that the user reads, with a search over names, sites, subjects and descriptions, with or without accents. Up to six suggestions come first, each with the followed feeds that led to it. Opening it, searching and the suggestions ask no site. "Latest articles" asks the site of one feed for its newest five titles and stores nothing. Following takes one click, and so does taking it back.

**Icons and thumbnails.** Each feed stands with its icon in the sidebar, on the cards, in the reader and on the Feeds screen. Without one there is the first letter of its name, in a quiet colour worked out from the name. In Discover the icons ship with the app, so browsing asks nobody. A followed feed has the one that was loaded for it there, if there is one. In a list the thumbnail stands after the title, 72 by 48. No row changes its height when one arrives, and in Priority its room is kept from the start, so nothing moves. The 20 newest articles of each feed and saved ones get theirs in the background, and older ones when the user rests on them. "Pictures in lists" in Settings turns thumbnails off, and then none is fetched. Icons stay.

**Two layouts, chosen in settings:**
- **One list** (default): opening an article takes over the main area.
- **Three panes:** the article opens beside the list.

Layouts are separate views over the same data, selection and commands, registered in one place. Adding one must not change the rest of the app.

**Actions:** open (marks read), done, save, thumbs up, thumbs down, summarize. Keys from the mockup: J and K move, Enter opens, Esc goes back, E marks done. In a comparison of two versions, N goes to the next change and Shift+N to the previous one.

**Size of letters:** every text of the app grows with the size that the user chose, so letters have their size in rem and the lint refuses a fixed one. At twice the usual size, in a window of 640 by 480, everything can still be reached, and the article keeps a good part of the window: the toolbar of the reader scrolls away with the text when it would take more than a third of the pane, its buttons keep only their icons where there is little room, and the player keeps to one row. A message that does not fit scrolls. No word of a button breaks in the middle: the length goes below "Play", and in a very narrow pane its icon goes. An article has a size of its own, and the controls of the reader grow with the app.

**Reader:** a clean reader mode with text size, line width, spacing, font (serif, alternative serif, sans, mono; on macOS: New York, Charter, San Francisco, SF Mono or Menlo) and background (auto, white, sepia, night). Settings apply to every article. What opens from the reader, such as a menu, has the colours of its background. What belongs to the app, such as the command menu and messages, keeps those of the app. **[call]**
- A comment stands in a frame of its own before the title. Its label is in the app's words: "From", the name of the feed, and the host that answered. On hosts that many people share, the part of the address with the owner follows, such as `medium.com/@ana`. Both are shown also when the address looks private, and never anything else of it. For a feed that the user marked as private, or one at home, the label says "a private feed" instead. A name can take two lines, and the host is never cut. Screen readers hear the frame as a region with that name, and where it ends. Its headings start below the label.
- A comment higher than about 13 lines shows about ten, or less in a small window, with a button for the rest, so that the title below stays in sight. A link in the hidden or faded part opens it when it gets the focus, and so does opening a part that was folded. What changes the height of the frame does not move the text that is read below it. Videos and audio in a comment have no button, because the original page is that of the other site. **[call]**
- **Versions** have one line under the date, and only in an article with more than one text: "Text updated 28 December, 14:10", "See what changed" and "3 versions". When a newer text waits, the line stands apart, gives the reason, and offers "Show the newest". An update brings no article back to Home, leaves "read" and "done" as they are, and puts no mark in the lists.
- "See what changed" compares the shown text with the one that the user read or saved last, or else with the one before it, or with the one that waits. Removed words are struck out, added ones underlined, and signs at the side say the same without colour. Three or more paragraphs without changes are folded.
- "3 versions" opens a list, the newest first. An old version stands in the place of the article, with a bar that says when it is from and leads back. Its links open and its pictures load. It has no sound, and no "Save", "Open original" or "Done", because these belong to the article. Esc goes back to the same place in the text.

**Media:** an audio player with speed control and remembered position. YouTube plays inline (section 13), which is paused: videos open the original page. No downloads or transcripts.
- Audio streams through Rust with seeking, temporary buffering and its own limits, so the UI never contacts the network. Direct video files play the same way. Video from other sites opens in the browser. **[call]**
- One player stands below the lists and the reader, and goes on when the screen changes or the window closes. It has the title, play and pause, back 15 seconds, forward 30, a slider, the speed and close. Speed is one setting for all podcasts. **[call]**
- The position of an episode is kept, also when the app ends while it plays. The end waits for that at most about one second: when the database is busy for longer, what was heard since the last save is lost, up to about 10 seconds, or the last jump or pause. An episode that was heard to the end stays in the lists. Sound in the text of an article plays in the same place, without a position. **[call]**
- Nothing is loaded before the user presses Play. A server that cannot send parts of a file is not played, and the original page is offered. **[call]**

## 12. Languages and platforms

**Languages.** English, Spanish and Portuguese ship in v1. Adding one means adding a translation file, not changing code.
- Every visible string comes from a translation file, including menus, errors, ranking reasons and topic names. CI fails on hard-coded text or missing translations.
- Plurals, dates, numbers and sorting follow the chosen language. Strings are never built by joining fragments.
- Core returns codes and values, never sentences. The UI turns them into text.
- The app follows the system language, can be changed in settings, and falls back to English. **[call]**
- Styles use logical directions (start and end), so right-to-left languages can be added later. **[call]**
- Portuguese starts as Brazilian. **[call]**
- The app's language and the languages the user reads are separate settings.

**Platforms.** v1 ships on macOS. Windows and Linux follow.
- Anything specific to an operating system sits behind an interface in `desktop`: credentials, tray, launch at login, notifications, updates, fonts.
- The app updates itself from its channel, stable or dev, and only restarts when the user asks. A build from somebody's own computer never updates. See [docs/releases.md](../../releases.md).
- Shortcuts are defined by meaning, then shown as Cmd or Ctrl.
- CI builds and tests `core` on macOS, Windows and Linux from the first commit, and builds `desktop` on macOS. **[call]**
- Each platform uses a different web engine, so UI features must exist in WebKit, WebView2 and WebKitGTK.
- Tauri's documentation warns that on Linux it cannot tell a frame's requests from the window's own. The inline YouTube player, which is paused, must therefore use a separate window there, unless a security review clears it.

## 13. YouTube player

**Paused by the owner on 2026-12-27.** It is not part of v1's phases for now; the roadmap lists it under "Later". Until then videos open the original page. The rest of this section holds for when it returns.

YouTube's terms allow only its own embedded player. The block shows a thumbnail and title; nothing from the player loads until the user clicks play.

The frame loads a small page from a loopback server in the app, which embeds YouTube. This avoids Error 153. That server listens on 127.0.0.1 on a random port, runs only while a player is open, serves only that page, checks the Host header, and accepts only valid video IDs. It is macOS-only until each platform is reviewed.

A throwaway test in a packaged build comes first. It must show that video plays, fullscreen can be entered and left, and calls from the frame to the app are rejected. If any fails, use a separate player window with no permissions. The frame is sandboxed and cannot navigate the main window. Every video has an "Open in YouTube" button, for videos that disallow embedding and for Premium users, because the player stays signed out.

## 14. Security

Security is paramount in this project. The threat model, defences and accepted risks are in [docs/security.md](../../security.md), which is part of this design.

## 15. Errors

- A failing feed keeps its old items, retries with backoff, and shows a quiet marker with the reason. No pop-ups.
- Feeds that stopped stand in one list on the Feeds screen, with the reason and since when, and with a mark in the sidebar. The user can try again, look for a new address on the site, replace the feed or remove it. Another feed of the same site in the catalogue is offered at once.
- Replacing a feed gives the other one its folders and settings, and keeps only the saved articles of the old one. It is one transaction, and so is its Undo, so quitting leaves one of the two states. Undo is there until the app ends.
- AI failures never block reading. Jobs retry a limited number of times; an invalid response is discarded, not shown.
- Work is stored as jobs, so quitting mid-task loses nothing.

## 16. Testing

- Real feed and page samples with expected blocks.
- A hostile set: script injection, broken XML, decompression bombs, redirect-to-private-address, SQL and FTS strings, prompt injection. It runs in CI.
- Fuzzing of the block converter.
- `store` tests against real SQLite, including migrations.
- AI tests against recorded responses, including malformed ones. No live calls in CI.
- UI tests for keyboard flow in both layouts, and in all three languages for text that no longer fits.

## 17. Order of work

See [the roadmap](../../roadmap.md). Phase 1 must be usable every day by itself. Each phase gets its own plan.

## 18. Left to the builder

Exact schema, component structure, ranking weights, topic list contents, the feeds of the first run, and visual detail within section 11.
