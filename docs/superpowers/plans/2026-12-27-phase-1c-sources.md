# Phase 1c: All Sources Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Each task may run in its own Orca workspace; "Order and ownership" says which can run side by side.

**Status:** reviewed, and changed after the review. "Decided" says who decided what. No work has started. Before Task 1, `pguridi/feed-without-pictures` must be in `develop`, because it brings migration 007.

**Goal:** Follow podcasts, Bluesky, Mastodon, GitHub, arXiv, Substack, Medium and Hacker News by pasting a link, start from bundled lists, see a story once even when several sources have it, keep feeds in folders, move them in and out with OPML, and search everything.

**Architecture:** Each source is one file behind version 2 of the source contract: it resolves a link to a feed address and reads the answers that core fetches. Merging groups articles under a lead article and never moves or deletes what a feed said. Search keeps a small trigram index of folded text and checks each match in Rust. A whole refresh becomes one type in core, so a server can use it too.

**Tech Stack:** As in 1a and 1b. New direct dependencies: `quick-xml` 0.42 (MIT, already in the lock file through `feed-rs`), `tauri-plugin-dialog` 2.9 (MIT or Apache-2.0, new).

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 5 to 9, 11, 12, 15 and 16, and `docs/security.md`.

**Not in 1c:** YouTube as a source and its player (paused, see the roadmap); keeping original pages, which stays an item of its own in the roadmap; audio, the menu bar icon, fetching while closed (1d); ranking by points, labels (phase 2); better extraction and the paywall signal (their own roadmap items). See "Open items of 1a and 1b".

## Decided

| Question | Answer |
|---|---|
| YouTube | Paused by the owner. It is in neither 1c nor 1d; see "Later" in the roadmap. A YouTube feed that somebody pastes works as an ordinary feed, and videos open the original page, as today |
| GitHub releases | Through `releases.atom`, which each releases page advertises but no GitHub document that we found describes, and which `robots.txt` closes to crawlers. **By the coordinator, owner to confirm.** The alternative is GitHub's documented REST API, also without a key, but limited per hour and address |
| Merging | Articles are grouped under a lead, and nothing is moved. Decided by the owner |
| Folders | Real and nested, so that OPML maps one to one, up to 32 levels. Decided by the owner. A feed is subscribed once and may stand in several folders, because exports of other readers have that. **That part by the coordinator, owner to confirm.** The schema fits both answers |
| The sidebar | The tree of folders and feeds stands under Home, Saved and Search, and scrolls by itself, so that Settings is always visible. A click on a folder or a feed opens its list. A narrow window, with icons only, reaches the tree through the Feeds screen. Decided by the owner. The Feeds screen has the same tree in every window, with the details of each feed. **By the coordinator** |
| Escape | In an article it goes back to its list, and in the list of a folder or feed to Home. **By the coordinator** |
| Removing a folder | Its feeds and folders move one level up, with Undo. Nothing is unsubscribed. **By the coordinator** |
| Left out of 1c | Original pages and their migration, changing addresses in OPML, "Also show in", and "Also unsubscribe". **By the coordinator** |
| Added to 1c | "Mark all as done" for a feed and a folder, with Undo; "120 of 800 checked" after an import; articles that are old when their feed is added are no news. See "Old articles". **By the coordinator** |
| Limits | One daily limit for all feeds together, and at most 2 requests at a time for each host, images not counted. **By the coordinator** |
| Two addresses of one feed | `http` and `https`, or with and without a last slash, are one feed only when the site itself redirects one to the other. **By the coordinator** |
| Backups of the database | Two are kept: the one just made and the highest other one. **By the coordinator** |
| How often feeds are checked | A setting of the app, "Automatic" by default, and an override for each feed. Decided by the owner. See "Intervals" |
| "Always load the full page" | A switch for each feed, for those that cut their text without a sign. Decided by the owner. The page is shown only when no line of the feed is missing on it, the rule that also holds for pictures. The last line of the feed may be cut off. **By the coordinator**. Migration 007 already loads the page when a feed says that it left out pictures |

## Open choices

The design leaves these open. Each is the simplest that works. None stops Task 1, and none changes migration 008.

| # | **[call]** | The alternative |
|---|---|---|
| 1 | Medium, like Substack, is read from its feed only, never its pages | Load Medium pages too; ours got a 403, and Medium's terms could not be read |
| 2 | A merged article sorts by the newest date among its sources | The date of the original, which would hide an old story that Hacker News brings up today |
| 3 | An address that two articles of one feed share never merges, so podcast episodes stay apart | Compare titles as well, which splits stories that Hacker News renames |
| 4 | "Read" is also kept when two articles merge, like "saved" and "done" | Show it as unread again |
| 5 | The index holds trigrams without positions, 0.46 times the size of the text, and Rust checks each match | An index with positions: 3.5 times the text, about 1.7 GB for 100,000 articles |
| 6 | Search results are newest first, without excerpts of the text | Best match first, which has no stable paging while articles arrive |
| 7 | Search leaves out articles of removed feeds, unless saved | Find them too |
| 8 | Terms of one or two letters match whole words, and stop after 2 seconds | Match inside words, where "AI" finds "said" |
| 9 | Hostile list feeds: once a feed used its 80 MB, its other items are not converted (632 to 221 MB in the trial). They lose text and description | Parse in a helper process, which returns all memory but is a new moving part |
| 10 | Images on a private address stay blocked, also for an allowed feed | A second image cache with its own permission |
| 11 | arXiv papers are one article for all revisions, and replacements of papers we do not have are skipped | Each revision as news |
| 12 | Links to `substack.com/@name` are not recognised | Resolve them by reading undocumented pages |
| 13 | Eight starter topics; the owner approves the list of feeds in Task 14 | More topics with fewer checked feeds |
| 14 | Things are moved with a menu and with Option and the arrow keys | Dragging as well, which needs a library and still a way without a mouse |
| 15 | Importing adds and never moves: a folder with the same name in the same place is used again, and what is there keeps its place | Put each import in a new folder, so that a second import doubles everything |
| 16 | The fixed intervals are 15 and 30 minutes, 1, 3, 12 and 24 hours | Any number of minutes, which needs a field and its errors |
| 17 | "Mark all as done" leaves what came into the list after it was loaded: the first page tells its moment, and the UI gives it back. For a list that is not on the screen, it marks all that is there | Mark that too |

## Sources: is access allowed, free and without a key?

Checked on 2026-12-27. "Answered" means that a request with the user agent `feedstone/0.1` got the feed.

| Source | Address | What its documentation says | Result |
|---|---|---|---|
| Podcasts | The show's own feed | Published for podcast apps | In |
| Podcast search | `itunes.apple.com/search`, `/lookup` | [Search API](https://performance-partners.apple.com/search-api): about 20 calls per minute, and no key is mentioned. Artwork and previews only to promote, beside a store badge, so we show neither. The page does not document `feedUrl`, but the answer has it. robots.txt closes `/search` to crawlers, but this is a documented API and runs only when the user asks | In. Answered |
| Bluesky | `bsky.app/profile/<name>/rss` | Shipped in December 2023, [discussion in its repository](https://github.com/bluesky-social/atproto/discussions/1662). Profiles advertise it with `rel="alternate"`, and robots.txt allows it. A profile hidden from visitors is reported to answer 403 | In. Answered |
| Mastodon | `<server>/@<name>.rss` | [Documentation](https://docs.joinmastodon.org/user/network/): "Every account and tag page provide an RSS feed". [300 requests in 5 minutes](https://docs.joinmastodon.org/api/rate-limits/) | In. Answered |
| GitHub releases | `github.com/<owner>/<repo>/releases.atom` | Not in its documents. Advertised with `rel="alternate"` on each releases page. The [terms](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service), D.8, do not restrict use of public repositories. robots.txt has `Disallow: /*.atom$` | In, see "Decided". Answered |
| arXiv | `rss.arxiv.org/rss/<category>` | [RSS help](https://info.arxiv.org/help/rss.html), [terms](https://info.arxiv.org/help/api/tou.html): one request every 3 seconds, one connection. Empty at weekends | In. Answered |
| Substack | `<name>.substack.com/feed` | [Help](https://support.substack.com/hc/en-us/articles/360038239391-Is-there-an-RSS-feed-for-my-publication), seen only through a search. The [terms](https://substack.com/tos) forbid crawling and scraping | In, feed only. Answered |
| Medium | `medium.com/feed/@<name>`, `/feed/<publication>`, `/feed/tag/<tag>` | [Help](https://help.medium.com/hc/en-us/articles/214874118-Using-RSS-feeds-of-profiles-publications-and-topics), seen only through a search: member stories are never complete. The terms answered 403 and are unread | In, feed only. Answered |
| Hacker News | `news.ycombinator.com/rss`, `hacker-news.firebaseio.com/v0/item/<id>.json` | [API](https://github.com/HackerNews/API): "There is currently no rate limit", no key is mentioned. None of its pages that we read names the feed | In. Answered |

**YouTube is paused.** What was found, for when it returns: [Help](https://support.google.com/youtube/answer/6224202?hl=es-419), seen only through a search, tells people to paste a channel's address into an RSS reader, and the [developer guide](https://developers.google.com/youtube/v3/guides/push_notifications) gives the address of the feed. Against it, the [terms](https://www.youtube.com/t/terms), read in Spanish, forbid automated access in general, and [robots.txt](https://www.youtube.com/robots.txt) has `Disallow: /feeds/videos.xml`.

**Left out:** Bluesky custom feeds (no public feed), Substack profiles, and hnrss.org as a built-in source, because it is not from Hacker News. Its address still works as an ordinary feed.

## Global Constraints

- Everything under "Global Constraints" of the plans of 1a and 1b still holds: no HTML in the UI, SQL only in `store`, codes instead of sentences, text in three languages, permissive licences, no source of Chaski or Folo.
- Work branches from `develop` and goes back there.
- A migration is frozen from the moment it reaches `develop`, because dev builds have users too. 001 to 006 are frozen, and 007 is taken by `pguridi/feed-without-pictures`. A mistake found later gets a new migration.
- A source gets no fetcher, store or key. It names requests, and core makes them under the usual limits.
- Limits: 50 MB per feed in 24 hours, as today. All feeds together 2 GB in 24 hours; after that, each feed may still add 250 KB a day, so that none is silenced by others. 6 requests at a time, and 2 for each host, which means a name with its port. Images count for neither; automatic checks between 15 minutes and 24 hours; arXiv one request per 3 seconds.
- Hacker News points are looked up only for items that came from Hacker News.
- User agent `feedstone/0.1`. No personal details in any request.
- `pnpm tauri dev` uses the data of the installed app. Never run a branch there whose migration is not in `develop` yet: it can still change. Give `Options::folder` another folder.
- Disk space is short. Look at the free space before starting a Rust workspace, run at most three at a time, and remove `target/` of a workspace after its merge.
- Speed is measured in release builds with 100,000 articles and 1,000 feeds, 10,000 of the articles in groups. 20,000 hide a wrong index. For Home and the lists, a test in `store/home.rs` counts the steps of SQLite instead, which are the same on a busy computer and in a debug build.
- After each task: `simplify`, the tests again, then review.

## Review Focus

1. A hostile feed links to a newspaper's article and gives a false text. The newspaper's own words are shown, or the page is loaded; the false text never replaces them. (Task 5)
2. An existing library of 100,000 articles meets merging and search for the first time: the app opens at once, and the work is done in the background, also after quitting halfway. (Tasks 5, 7, 10)
3. An OPML file from another reader with 2,000 feeds in nested folders, half of them never answering: the import ends at once, other feeds are still checked, reading stays smooth, each dead feed shows a quiet marker, and importing the file again doubles nothing. (Tasks 4, 8, 9)
4. The article on the screen merges into another one while it is read: the reader stays open, and done and saved act on the merged article. (Tasks 5, 11)
5. A link looks like a Mastodon profile on a site that is none, such as `youtube.com/@name`: it is treated as an ordinary link, as today. (Tasks 2, 4)

## Folders

**In the store.** `folder` has a parent, a name and a position. `folder_feed` holds the places of a feed: one row for each folder it stands in, and a null folder for the top level. The tree shows a feed in each of its places. Both are user data like `subscription`: UUIDv7, update time, device, deletions as markers.

- **Order.** Folders and feeds beside each other share one order, as in OPML. `position` is text that sorts byte by byte: the digits of a fraction, from `0-9A-Za-z`, never ending in `0`. There is always a position between two others, so a move changes one row, and two devices that sort at once do not overwrite each other. Equal positions, which only sync can bring, are ordered by ID; moving something between two of them gives the second a new one too.
- **Reading never fails.** Sync may bring a parent that is deleted, or folders inside each other. A folder with a deleted parent is shown at the top level. A circle is broken at its folder with the lowest ID, which is shown at the top level with the others still inside it. So is a folder at level 33, with what it holds. A subscribed feed without a live place is shown at the end of the top level, in the order in which feeds were added. Each write first stores these repairs, so that the tree is as it was shown.
- **Removing a folder** gives what it held to the folder above it, in the same order and in its place. A feed that already stands there keeps only that place. Undo brings back the folder, with what is still where the removal put it.
- **Removing a feed** unsubscribes from it everywhere, and Undo brings back its places. Adding it later as a new one starts at the end of the top level, without what was chosen for it. Only a feed that was private stays private, by hand or by an import, or an export would show its address without a word.
- Two folders beside each other may have the same name, because OPML allows it.

**In the app.** The tree stands in the sidebar between Search and Feeds, with its own scrolling. The name of a folder or a feed opens its list: newest first and without what is done. The list of a folder also has the articles of the folders inside it, each once. It is one more list for the layout that is in use, so neither layout changes: in One list an article takes over the main area, and in Three panes it opens beside the list. The sidebar marks the folder or feed that is open. Escape goes from the article to the list, and from there to Home. Below 1000 pixels the sidebar has only icons, and the Feeds screen has the same tree.

**Unread counts** stand beside feeds and folders. A folder counts an article once, so its number can be lower than the sum of its feeds. Reading or marking an article lowers the counts at once in the UI; the store is asked at most every 5 seconds.

**OPML.** Reading a file into an empty app and writing it again gives the same tree, order and names. This is not kept:

- Private feeds, unless the user includes them, as the design asks. The app says how many were left out. Their folder stays, also when it is then empty. Two more kinds count as private here, whatever the user chose for them:
  - A feed whose address is that of a private feed in another spelling, also when that one was removed. Here the scheme, `www.`, last slashes, the fragment and parameters that only track a reader make no difference. A feed that is private only because of the login in its address, without a mark, keeps out only itself, or a file could keep a feed of the user out of every export.
  - A feed on the home network or this computer: at an IP address, by the check that the fetcher makes for a link, at `localhost`, `*.localhost` or `*.local`, or at a host that the user allowed for a feed. No DNS is asked, so another name, such as `nas.lan`, counts only when it was allowed.

  These addresses do not leave as the site or the name of another feed or as the name of a folder either. For those at home, a name counts only as a whole link, because `10` and `localhost` are ordinary names too. An export with private feeds hides none of this.

  When the user marks a feed as not private, removed feeds with another spelling of its address lose that mark too, and it is exported again. One that is followed keeps its own mark, and both stay out. An import or a merge never takes a mark away.
- That a feed is marked as private, when its address does not look like it.
- The head of the file, comments, and attributes other than `text`, `title`, `type`, `xmlUrl` and `htmlUrl`, such as categories and the settings of other readers. When `text` and `title` differ, `title` wins.
- Characters in names that hide or reorder text, as in all other titles; those that join letters stay. A name that then shows nothing counts as none.
- A name that is the address of the feed itself, also in the other spellings of "Two addresses", or another address with a login or a likely token. A site like that is left out too, and any site loses its login and the part after `#`: the UI shows both. The same rules hold when a file is written, for what is stored already.
- Outlines that are neither a feed nor a folder, such as links. An outline without an address or anything inside it counts as an empty folder.
- Whatever is inside the outline of a feed, folders too: it moves behind that feed, in the same order. A feed that comes twice in one folder is there once, and a feed with two names keeps the first.
- The spelling of the XML, and of an address where the rules for addresses allow several. No source changes an address: what a file calls a feed is asked as it is. An address that later turns out to be another spelling of the same feed is exported as that one; see "Two addresses".
- A feed without a name gets its own title. Control characters in names, line breaks included, become spaces, because XML cannot hold most of them.
- What is above a limit. The import says how many were left out, and a feed that was to be in three folders counts once. The end of a file that is cut counts as one, and so does an outline without anything inside whose attributes cannot be read. What a damaged tag or a lost end held is not known.
- What would make the written file larger than one that can be read: a small file can hold a feed with long texts in thousands of places. What comes after that point is left out and counted, and a feed whose tag would be too long only loses its site.
- Feeds above 5,000, when the file is read again. An app with more than 5,000 feeds exports all of them, but a file is read only up to that number.

A file never holds what only feedstone knows, such as importance or intervals.

## Old articles

When a feed is added or imported, most of what it holds is no news. Only the first answer with articles after the user added the feed can bring old ones: an article in it is **old** when it was published more than 7 days before the feed was added, or when it has no date. The newest one of that answer is always news, or a feed that is rarely written, or gives no dates, would look empty. It is one and not several, because an import brings many feeds. What comes later is always news, because some feeds give each post the same old date. That is worked out once, when the article arrives, and stored for the user in `item_state.is_old`. Known limit: when a crash or the daily limit cuts the first answer short, the rest of it comes later as news.

An old article does not count as unread, is shown as read, and is neither in Home nor in the daily set. It stays in the list of its feed and its folders, and search finds it. In a group, one source for which it is news is enough: when Hacker News brings up an old post today, it is in Home.

The first answer is the first one that brings an article, so this also holds for a feed that answers for the first time weeks after an import: what was published since then is news. Articles that appear while the app is closed for two weeks are news as before. Feeds from before migration 008 have no old articles.

**For the sync, later:** `is_old` can create a row in `item_state`, with a new update time. A row that has nothing but `is_old` must never win over one from another device, or it would undo "saved" there.

## Two addresses

After a fetch, the final address may differ from the feed's only by `http` and `https`, with their usual ports, or by one last slash. Then the site itself says that both are the same, on the same host. If no other feed has the final address, this one takes it, also from a feed that the user had removed, which gets the old address in return: the articles and what was read are with the feed that is followed. If the user follows one that has it, that feed stays, and this one is removed. Nothing of the user is lost: the one that stays keeps what was chosen for it, and gets the name, the interval and "private" of this one where nothing was chosen. It is important, private and opened as full pages when either was. It gets the places, also the one at the top level that a feed without a place has, and the permission for a private host. The articles move to it with their states. Where it has the same story, and `may_finish` allows it, its article gets read, done, saved and the picks, and the old article keeps none of them. A change from `https` to `http` is never taken. Nothing is guessed without such a redirect: some sites answer differently.

**The same story** is found by the ID first, when the title, the date or, for entries without a date, the link agrees too, because a feed can use an ID again. Without one by ID, the link, the title and the date must all be the same, because all episodes of a podcast can have one link and one title. Each counts only when exactly one article of each feed fits. In doubt, which is when several fit or a date is missing, nothing is carried over and the old article stays with the removed feed: it leaves Home, but what was saved is still in Saved. Both feeds are read once and compared in memory, so one link or one ID for thousands of entries costs nothing extra.

Adding a removed feed again by its old link takes that feed when the final address has none, and settles its address.

**With the groups of Task 5:** the states and the picks are those of the lead, so two articles in one group need nothing. For two that are not, such as the episodes of a podcast with one link, `merge::replace` moves them with `states::hand_over`, the one rule for joining states, and leaves nothing with the removed feed. The story is news when it was that at either address. When an article of another feed is in the old story, also of a removed one, what the user did stays with that. The two addresses can give one ID and title with different links. Then `may_finish` decides too, and when it says no, nothing passes: the entry is open at the address that stays, and what was saved stays in Saved as the user saw it. Nothing passes either while the other entry is in a group and waits for `place`, because its feed is being saved or the app was closed: it is then still in the story that it may be about to leave. `merge::place` then groups the articles that moved. When the feed has two for one page after that, its articles leave the group, and what the user did stays with the rest of it or, without any, with the lead. An article that stays at the removed address without a group gets an empty `page_key`: with the others gone it would look like the only one for its page, and could join a story again. Loading its page does not change that.

## Refreshing many feeds

A server that never answers takes 30 seconds, so 1,000 of them would block everything for more than an hour. Six feeds are asked at a time, and the next one starts as soon as one ends. (Until 2026-12-28 a refresh worked in rounds, and each waited for its slowest feed.)

1. First the feeds that worked the last time. Up to 50 of them stand in line or are asked.
2. Then those that were never checked or failed, up to 12. They also get the places that the first ones cannot use, because those wait for their host.

At most 4 feeds of one host are among them. With 2 requests at a time for each host, a slow host then holds 2 of the 6 places. At most 250 feeds of the first kind go before a waiting one of the second, so slow feeds starve no new ones.

The list of what is left is made again within a second when another feed becomes due, when somebody asks for a refresh, such as after a second import, and at the latest after a minute. A feed that was removed meanwhile is not asked when its turn comes. After an error of the database no more feeds are started, and those that were not asked stay open for the next refresh. When the user asks for a refresh, or the restart of an update waits, the feeds that only stand in line leave it, and those that are asked end, which takes about 30 seconds at most. The refresh that ran before then waits until the other one ends, because it asks for the same feeds. A refresh ends when each feed had its turn. Until then one that works is asked again when it is due again, because hundreds of dead feeds take hours. The day is closed when all feeds of the first kind had their first turn, so an import does not hold it back. A feed that waits for its host or its source holds none of the 6 places.

An automatic refresh leaves a feed alone that was asked in the last 15 minutes, by the clock, also when nothing could be saved because the disk is full. When a host answers 429 or 503 with `Retry-After`, it gets no automatic request until that time is over, at most a day, for any of its feeds, and a source is asked for no more of `more`. This is kept in memory, so it is forgotten when the app ends; the feed that was answered keeps its own pause in the database. A click asks one feed of such a host: if it answers anything else, the pause is over and the others follow, and if it asks for a pause again, they wait.

**Offline.** When no feed was reached, neither in this refresh nor in the last 15 minutes, up to 3 healthy feeds are asked, on hosts that want no pause. If none answers, the failures are taken back, and the feeds are due again in 5 minutes. Otherwise they count. When there are healthy feeds left but each wants a pause, nobody can be asked: then feeds on two or more hosts that had worked and now cannot be reached mean that this computer is offline, and the failure of a single one counts. But a feed that worked before, and fails for the first time before any other was reached, is tried again after 5 minutes once: the network may just have come back.

**Known and left:** a refresh that passes midnight closes the new day only in the next one. The limit of 2 requests counts the host that is asked, so up to 6 feeds can meet on one host that they redirect to.

## Intervals

For each feed, the first that applies:

1. **A pause that the server asked for**, also when the user asks to refresh. As today, it is cut at 24 hours, so that no server can silence a feed for good.
2. **The backoff after a failure:** 30 minutes, doubled with each failure up to 24 hours, as today, whatever interval is chosen.
3. The feed's own choice. It may also be "Automatic".
4. The app's choice, which is "Automatic" at first.

"Automatic" is a quarter of the usual gap between the feed's last posts, within 15 minutes and 24 hours, and 30 minutes when there are too few dates. When a feed that was measured before has too few for a while, as some at weekends, it keeps what was measured. It is measured on every successful fetch, also when a fixed interval is chosen, so that switching works at once. The gap between two requests to one source, such as arXiv, always holds as well.

A shorter choice counts from now, and a longer one from the next check. Refreshing by hand ignores intervals, as today.

## Order and ownership

```
007 (feed-without-pictures) ──> Task 1 ──> 2, 3, 4, 5, 7, 8 ──> 6, 9 ──> 10 ──> 11, 12 ──> 13 ──> 14
                                 008       5 (009), then 7 (010)
```

This is the order in which work reaches `develop`. It can be built like this:

| Step | At the same time | Needs |
|---|---|---|
| 1 | Task 1 alone | 007 in `develop` |
| 2 | 2, 3, 4, 5, 7 and 8 in core; 11 and 12 in the UI, against the sample API | Task 1 |
| 3 | 6 and 9 | 6 needs 5, which fills `no_pages`, `full_page` and `origin`. 9 needs 5, 7 and 8: groups, the connection for counts, and OPML for its tests |
| 4 | 10; 13, against the sample API | 10 needs 2 to 9. 13 needs 11 and 12 |
| 5 | 14 | All |

With three Rust workspaces, start 5, 4 and 7, because 9 waits for 5 and 7, and 4 is the longest that 10 waits for, then 8, 3 and 2, and 6 and 9 last. Tasks 11 to 13 reach `develop` only after 10: otherwise a dev build would show buttons that do nothing. The tests of 7 about groups are written once 5 is merged. A file has one owner after Task 1. Whoever needs a change in another's file asks for it.

| Task | Owns | Migration |
|---|---|---|
| 1 Contracts | Everything it changes, until it is merged | **008** |
| 2 Link sources | `sources/{bluesky,mastodon,github,substack,medium}.rs`, `tests/link_sources.rs` | |
| 3 arXiv, Hacker News, podcasts | `sources/{arxiv,hacker_news,podcasts}.rs`, `tests/special_sources.rs` | |
| 4 Refresh and intervals | `pipeline/{mod,landing,refresh,subscribe,pace}.rs`, `store/{schedule,settings,address}.rs`, `settings.rs`, `sources/feed.rs`, `desktop/src/{refresh,backend,updates}.rs` until Task 10, `tests/refresh.rs` | |
| 5 Merging and old articles | `store/{articles,merge,states,home,feeds,images}.rs`, `store/counts.rs` until Task 9, `extract/{metadata,choose}.rs`, `tests/merge.rs` | **009** |
| 6 Full pages | `pipeline/page.rs`, `extract/words.rs`, `tests/pages.rs` | |
| 7 Search | `search.rs`, `store/{search,mod}.rs`, `tests/search.rs` | **010** |
| 8 OPML and starter lists | `opml.rs`, `starter.rs`, `starter/lists.json`, `examples/starters.rs`, `tests/{opml,starter}.rs` | |
| 9 Folders and lists | `store/{folders,position,lists,counts}.rs`, `tests/{folders,lists}.rs` | |
| 10 Desktop | `crates/desktop`, `ui/src/api/{index,tauri,types}.ts` | |
| 11 UI: search, lists and reader | `ui/src/{search,reader,home,commands,keyboard,layouts}/`, `ui/src/api/sample*.ts`, locale keys `search`, `reader`, `commands`, `home` | |
| 12 UI: feeds and settings | `ui/src/{feeds,starter,settings}/`, locale keys `feeds`, `starter`, `settings` | |
| 13 UI: the tree | `ui/src/folders/`, locale key `folders`; from Tasks 11 and 12, once they are merged, `ui/src/home/{Sidebar.tsx,Main.tsx,screens.ts}`, `ui/src/feeds/{FeedsScreen.tsx,useFeeds.ts}` and `ui/src/api/sample*.ts` | |
| 14 The whole app | Anything, after all others | |

Paths without a crate are in `crates/core/src/` or `crates/core/tests/`.

**Migrations.** The database counts how many have run, so they must reach `develop` in the order of their numbers, each complete. Nobody adds an empty file for later, because it would be frozen empty. Tasks 1, 5 and 7 each add their file, its line in `MIGRATIONS` and its fingerprint in `a_released_migration_never_changes`: these lines of `store/migrations.rs` are the only ones that they share. Before its change goes to `develop`, each task that has a migration runs it on a copy of a real database, never on the original. If another branch takes a number first, the ones that are not in `develop` yet move up. The SQL of 008 to 010 below ran on 26 databases of versions 1 to 4, through 007, without a lost row or a changed card.

**Other work on the same files.** Checked on 2026-12-27.

| Branch | Same files as 1c | What to do |
|---|---|---|
| `pguridi/feed-without-pictures`, still in work | `pipeline.rs`, `sources/{mod,feed,excerpt}.rs`, `extract/choose.rs`, `store/{articles,migrations}.rs`, `desktop/src/{api,backend,view,images}.rs`, `ui/src/api/{sample,types}.ts`, `ui/src/reader/`, the locale files, section 7 of the design | It goes first. Tasks 1, 4, 5 and 6 build on its `lacks_pictures` and `with_pictures` |
| `pguridi/release-channels`, still in work | `Cargo.lock`, `core/src/{settings,store/mod,fetch/client}.rs`, `crates/desktop/{Cargo.toml,build.rs,capabilities/main.json}`, `desktop/src/{api,backend,commands,lib,menu,refresh}.rs`, `ui/src/api/`, `ui/src/commands/commands.ts`, `ui/src/home/{Sidebar.tsx,useHomeCommands.ts}`, `ui/src/settings/`, the locale files | Best before Task 1, which touches most of these. Otherwise it goes in between two tasks, and whoever reaches `develop` second merges and runs the tests again. The tree in the sidebar must leave its "Restart" in view |

1c does not touch `.github` or `tauri.conf.json`. The dev app of that branch has its own identifier, and so its own data folder: a stable app never meets a database of a newer dev app.

## Contracts

Task 1 creates all of this, with working defaults, so that the others compile from the start. Until its task fills it: `search` and `articles_in` find nothing, `export` is empty, `done_all` marks nothing, `catch_up` does nothing, `settle_address` gives the same ID back, and `add_outlines` and the functions that change folders answer `NotFound`. `tree` gives every feed at the top level. `unread` counts for each feed from the start, or the dev app would lose its counts until Task 10; its folders are empty and `unchecked` is 0. The functions for what the user chooses for one feed (`set_feed_name`, `set_feed_private`, `set_feed_full_page`, `allow_host`, `feed_options`, and storing the choice in `set_feed_interval`) are complete, because no later task owns them. `Refresher` works, but asks one feed after another and ignores `allowed`, so a private address stays blocked; the app keeps its own loop until Task 4.

### The source contract, version 2 (`sources/mod.rs`)

```rust
pub const CONTRACT_VERSION: u32 = 2;

pub enum Resolution {
    Feed(Url),
    /// The feed's address is in the answer to this request. See `read_answer`.
    Ask(Request),
}

pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    /// `None` also for an address that is a feed already: it is never changed.
    fn resolve(&self, link: &Url) -> Option<Resolution>;
    fn read_answer(&self, link: &Url, answer: &Response) -> Result<Url, SourceError>; // default: NotAFeed
    /// Whether this source reads the feed at this address. Worked out from the address each time.
    fn reads(&self, feed: &Url) -> bool;
    fn plan(&self, feed: &Url) -> Request;                             // default: that of `FeedSource`
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError>; // default: that of `FeedSource`
    fn more(&self, feed: &ParsedFeed) -> Vec<Request>;                 // default: none. At most 30 are made
    fn parse_more(&self, feed: &mut ParsedFeed, answers: &[Response]); // default: nothing
    /// The least time between two requests of this source, which then uses one connection.
    fn gap(&self) -> Duration;                                         // default: zero
}

/// In the order in which they are asked. `FeedSource` is last and reads everything.
pub struct Sources(Vec<Box<dyn Source>>);
impl Sources {
    pub fn built_in() -> Sources;
    pub fn new(sources: Vec<Box<dyn Source>>) -> Sources;              // for tests; adds `FeedSource`
    pub fn resolve(&self, link: &Url) -> Option<(&dyn Source, Resolution)>;
    pub fn of(&self, feed: &Url) -> &dyn Source;
}
/// Whether an address probably holds a secret.
pub fn looks_private(url: &Url) -> bool;
pub const MAX_MORE: usize = 1;                                     // 30 until Hacker News gave all points in one answer
```

Most sources are feeds at an address made from a link, so they write only `id`, `resolve` and `reads`. `built_in()` asks in this order: Bluesky, GitHub, Substack, Medium, arXiv, Hacker News, Apple Podcasts, Mastodon, `FeedSource`. Mastodon is on any host, so it comes after those that know theirs. `Sources::resolve` gives `None` for a link that is not http or https, before it asks any source; an ordinary link is `Feed` with the same address, which may be a page that names a feed. `Resolution` has no `Debug`, because the address may be a secret. `FeedSource` sets `no_pages` from the generator "Substack" or "Medium", which is all that tells for a publication with its own domain, and `discussion` from the feed's comments link, without a login and never the feed's own address, so their sources need not. When the comments link is the item's link too, `feed-rs` drops it and `discussion` is `None`: a source that needs it takes `link`.

No link of a feed has a login: `FeedSource` gives none, and the store removes it from what any other source gives for a link, a discussion or an image. Blocks lose theirs in `convert_html`. `Store::save_items(items, answered)` takes the address that answered, after redirects, and stores no link that is only this address or the feed's own, also as a discussion; `add_feed` and `fill_feed` do the same with the site. Such a link leaves an item, and in the text its words stay. A source must leave those links in what it parses. The store still counts them when it compares entries, so that a stored entry is not edited by losing them. That is not so for a login that a feed wrote into its links before this version: such an entry is updated once, and one without a `guid` whose link had the login is stored a second time, while the first keeps it.

`ParsedFeed` gains `no_pages: bool`: the pages of its articles must not be fetched. `ParsedItem` and `NewItem` gain `discussion: Option<Url>` and `points: Option<u32>`. `NewItem` gains `origin: Option<Url>`, the site that answered, without the path except for the owner on a shared host (`site_of`); the pipeline fills it already, and it is stored from 009 on. Missing points keep the last ones, while a missing discussion removes the last one. The pipeline stores `no_pages` with `set_no_pages` at each successful fetch, before the items.

### Store

```rust
/// `name` is what the user or a file calls it, and stays when the feed has another title.
pub struct NewFeed { pub url: Url, pub name: Option<String>, pub site: Option<Url> }  // its `Debug` leaves out the URL
pub enum Outline { Folder { name: String, children: Vec<Outline> }, Feed(NewFeed) }
/// `id` is that of the folder, or of the place of the feed: a feed has one for each.
pub enum Node { Folder { id: Uuid, name: String, children: Vec<Node> }, Feed { id: Uuid, feed_id: Uuid } }
/// What a list shows.
pub enum ListId { Folder(Uuid), Feed(Uuid) }
/// What a removal changed, for Undo. The app keeps it until it is closed.
pub struct RemovedFolder { /* the folder, and the old place of all that it held */ }
/// `unchecked`: feeds that were never asked, whatever the answer.
pub struct Unread { pub feeds: HashMap<Uuid, u32>, pub folders: HashMap<Uuid, u32>, pub unchecked: u32 }
pub struct Added { pub added: u32, pub present: u32 }
pub struct FeedOptions { pub private: bool, pub full_page: bool, pub no_pages: bool,
    pub allowed_host: Option<(String, u16)>, pub interval: Option<Interval> }
pub struct ArticleSource { pub feed_id: Uuid, pub title: String, pub discussion: Option<Url>, pub points: Option<u32> }

impl Store {
    pub fn add_outlines(&self, outlines: &[Outline]) -> Result<Added, StoreError>;  // one transaction, nothing is fetched
    pub fn export(&self, include_private: bool) -> Result<(Vec<Outline>, u32), StoreError>;  // and how many were left out
    pub fn tree(&self) -> Result<Vec<Node>, StoreError>;
    pub fn create_folder(&self, parent: Option<Uuid>, name: &str) -> Result<Uuid, StoreError>;
    pub fn rename_folder(&self, id: Uuid, name: &str) -> Result<(), StoreError>;
    /// Moves a folder or a place. `before` is what it then stands before; `None` is the end.
    pub fn move_node(&self, id: Uuid, folder: Option<Uuid>, before: Option<Uuid>) -> Result<(), StoreError>;
    pub fn remove_place(&self, id: Uuid) -> Result<(), StoreError>;                 // never the last one of a feed
    pub fn remove_folder(&self, id: Uuid) -> Result<RemovedFolder, StoreError>;     // what it held moves one level up
    pub fn restore_folder(&self, removed: &RemovedFolder) -> Result<(), StoreError>;
    pub fn articles_in(&self, list: ListId, cursor: Option<Cursor>) -> Result<Page, StoreError>;
    pub fn unread(&self) -> Result<Unread, StoreError>;
    /// Marks all that is in a list as done at one time, which `undo_done_all` takes back. What came after `seen` stays.
    pub fn done_all(&self, list: ListId, seen: Option<Moment>) -> Result<(Timestamp, u32), StoreError>;
    pub fn undo_done_all(&self, at: Timestamp) -> Result<(), StoreError>;
    pub fn set_feed_name(&self, id: Uuid, name: Option<&str>) -> Result<(), StoreError>;    // `None`: the feed's own title
    /// The feed answered from another spelling of its address. Gives the feed that has it now.
    pub fn settle_address(&self, id: Uuid, answered: &Url) -> Result<Uuid, StoreError>;
    pub fn set_feed_interval(&self, id: Uuid, interval: Option<Interval>) -> Result<(), StoreError>;  // `None`: as the app
    pub fn feed_options(&self, id: Uuid) -> Result<FeedOptions, StoreError>;
    pub fn set_feed_private(&self, id: Uuid, private: bool) -> Result<(), StoreError>;
    pub fn set_feed_full_page(&self, id: Uuid, full_page: bool) -> Result<(), StoreError>;
    pub fn allow_host(&self, id: Uuid, host: &str, port: u16) -> Result<(), StoreError>;
    pub fn set_no_pages(&self, id: Uuid, no_pages: bool) -> Result<(), StoreError>;       // what the feed says
    pub fn fill_feed(&self, id: Uuid, title: &str, site: Option<&Url>) -> Result<(), StoreError>; // only while the title is empty
    pub fn catch_up(&self, limit: u32) -> Result<bool, StoreError>;                 // merge, then index; true while work is left
    pub fn search(&self, query: &Query, cursor: Option<Cursor>) -> Result<Page, StoreError>;
    pub fn save_page(&self, article: Uuid, page: NewPage) -> Result<(), StoreError>;
}
/// `final_url` is the address that answered. It is stored from 009 on.
pub struct NewPage { pub loaded_for: FeedVersion, pub final_url: Url, pub metadata: Metadata,
    pub tags: Vec<PublisherTag>, pub blocks: Vec<Block>, pub text: String }
```

**Adding and restoring.** `add_feed` of a feed that is present changes no choice. For one that is new or was removed, it sets `added_at`, clears the name and the choices, deletes the permission in `allowed_host`, and marks its places as deleted. It writes no place. `restore_feed` keeps everything.

`start_subscription(tx, feed)` in `store/feeds.rs` does this inside a transaction, for `add_outlines` too.

**A feed without a place** is shown at the end of the top level, by `Node::Feed` with the ID of the feed itself as `id`. The functions that take a place accept that ID, and the row that they write for it has it too. A deleted row with that ID comes back instead of a second one.

`Article` gains `sources: Vec<ArticleSource>`, `page_unused`, true when the page is there and up to date but the feed's whole text is shown instead, though pictures or the full page were wanted, `no_pages`, true when the feed of a member that may say so has it (see Task 6), and `full_page`, true when any member's feed has that. A card gains `feeds: Vec<Uuid>`, those of all members, and `done: bool`, true when the lead is done, in every list. `FetchState` gains `interval: Option<Duration>`, and `set_fetch_state` writes it: today's `INSERT OR REPLACE` would erase a column that it does not name. `FeedInfo` loses `unread`, and gains `private`, `full_page`, `no_pages`, `interval: Option<Interval>`, `checked_every: Duration`, which is what is in use, `paused_until`, `own_title`, and `named`, which tells whether the user or a file gave it a name. `title` is that name, else `own_title`, which is the feed's title, else the host of its address. `Settings` gains `reading: Vec<ReadingLanguage>` (`En`, `Es`, `Pt`), empty by default, and `interval: Interval`. `StoreError` gains `NotAllowed`, for a folder moved into itself or below level 32, an empty name, and the last place of a feed, and `Superseded`, for a search that a newer one ended.

```rust
/// In `settings.rs`. Stored as text, in the settings and for a feed. An unknown name counts as not chosen.
#[derive(Default)]
pub enum Interval { #[default] Automatic, M15, M30, H1, H3, H12, H24 }
/// `measured` is the automatic one, when there is one.
pub fn in_use(feed: Option<Interval>, app: Interval, measured: Option<Duration>) -> Duration;
```

`merge::lead(conn, article)` and `merge::shown(conn, lead)`, both `-> rusqlite::Result<Uuid>`, give the article that stands for one in lists, and the one whose content is shown. Until Task 5 both give the same ID back. Three hooks are empty functions at first. `merge::place(tx, feed, articles)` is called once after a whole document is saved, in a transaction of its own, with every article of it that is stored, changed or not. It is also called after a page is saved, in the same transaction, once for each feed of the article. `search::index(tx, article)` is called last by `save_one` when it wrote content, so not for an unchanged entry, and after the item is there, because the names and the site-wide tags of the feeds come through it, and last by `save_page`; for an article that is no lead it removes the row, and `place` gives what it changed, which its caller passes to `search::index_all` or `search::mark`. `search::renamed(tx, feed)` is the last of them: `add_feed`, `fill_feed` and `set_feed_name` call it last in their transaction, because articles are found by the names of their feeds. Whatever else writes a title or a name does the same: `settle_address` in Task 4 and `add_outlines` in Task 9. `fill_feed` comes before `save_items`.

`catch_up` calls `merge::backlog(conn, limit)` and then `search::backlog(conn, limit)`, both `-> Result<bool, StoreError>` with a `&mut Connection`, so Tasks 5 and 7 each fill their own. `articles::read(conn, id)` is `Store::article` for code that has the connection already: inside a hook, `Store::article` would wait for itself for ever.

Three places are shared, and each task changes only its own part, without asking:
- `tests/contract.rs` has a test for the defaults of each of Tasks 4, 5, 6, 7 and 9, named `until_task_<n>_…`. Whoever fills these functions removes that test, and leaves the others.
- `BACK_TO_VERSION_4` in `tests/common/mod.rs` takes back every migration after 004. Tasks 5 and 7 add what takes back 009 and 010, each at its start.
- `#[expect(dead_code)]` on `articles::read` in `store/articles.rs` goes when Task 7 uses it, or clippy fails. Task 7 removes that line, though Task 5 owns the file.

### Pipeline

`pipeline.rs` is split without changing behaviour: `pipeline/mod.rs` (errors, shared helpers), `subscribe.rs`, `refresh.rs`, `page.rs`, `landing.rs`.

```rust
pub struct Refresher { /* store, sources, fetcher, when each feed was last fetched */ }
impl Refresher {
    pub fn new(store: Arc<Store>, fetcher: Arc<Fetcher>, sources: Arc<Sources>, pace: Arc<Pace>) -> Refresher;
    /// `day` gives the local day of the moment when the refresh begins. `news` is called at most
    /// every 3 seconds while articles arrive, and not at the end: the caller tells the UI once more then,
    /// unless the answer is false, because no feed was asked.
    pub async fn refresh(&self, which: Which, day: impl Fn(Timestamp) -> Date, news: impl Fn()) -> Result<bool, StoreError>;
    /// The turn to refresh, or `None` while feeds are asked. Adding a feed holds it, as today.
    pub fn try_start(&self) -> Option<impl Drop + '_>;
    /// Waits for the feeds that are asked. The restart of an update holds it.
    pub async fn wait(&self) -> impl Drop + '_;
    pub async fn subscribe(&self, link: &Url, allowed: Option<(String, u16)>) -> Result<Uuid, PipelineError>;
}
pub enum Which { Due, All }
impl Fetcher {
    /// The host and port of an address on a private network, as `allow_host` takes them. `None` for a public one.
    pub async fn private_host(&self, url: &Url) -> Option<(String, u16)>;
}
/// In `pace.rs`. The app makes one, and everything that asks for feeds or pages shares it.
pub struct Pace { /* what runs for each host, and when each source was last asked */ }
impl Pace {
    pub fn new() -> Pace;
    /// Waits for the host of `url` and the gap of `source`, which is `None` for a page. Both are
    /// held until the result is dropped.
    pub async fn turn<'a>(&'a self, url: &Url, source: Option<&dyn Source>) -> Turn<'a>;
}
/// A type with a name: `impl Drop` would also borrow the address and the source.
pub struct Turn<'a>;
pub async fn load_full(article: Uuid, fetcher: &Fetcher, pace: &Pace, store: &Store) -> Result<(), PipelineError>;
// `PipelineError` gains `PagesNotAllowed`, which the UI gets as `refused`. Task 6 answers with it.
pub fn needs_page(article: &Article) -> bool;   // moves from desktop
```

Each request for a feed, for `more` or for a page takes a turn first and calls the fetcher only then, so that its 30 seconds begin after the wait. A page goes before the feeds that wait for the same host, because somebody is reading. The host is that of the address that is asked, not those that it redirects to. Images take no turn: a page with many pictures would be slow. The 6 places are those of a refresh: a page and a feed that is being added wait only for their host and their source, because somebody is waiting for them. The place of a feed is held until its articles are saved. One that asks for `more` gives it back before that, and is saved without one. The gap of a source is counted from the end of its last request.

`refresh(feed, fetcher, store)` and `subscribe(link, fetcher, store)` stay as functions for a program that does this once, such as the examples and tests. They have the built-in sources and a `Pace` of their own, so an app uses `Refresher`.

### Rust and the UI

```ts
search(query: string, cursor: string | null): Promise<SearchPage>;  // a Page with `indexing: boolean`, while `catch_up` has work left
findPodcasts(text: string): Promise<Podcast[]>;           // { title, author, link }
starterTopics(): Promise<StarterTopic[]>;                 // { id, feeds: { title, language }[] }
addStarter(topics: string[], languages: ReadingLanguage[]): Promise<number>;
importFeeds(): Promise<ImportReport | null>;              // { added, present, skipped }; null when cancelled
exportFeeds(includePrivate: boolean): Promise<{ leftOut: number; tooLarge: boolean } | null>;  // null when cancelled. `tooLarge`: feedstone cannot read it again
openDiscussion(articleId: string, source: number, url: string): Promise<void>;  // like `openLink`: `not_found` when it changed
allowPrivateFeed(link: string): Promise<FeedInfo | null>; // asks in a native dialog; null when refused. Only for the host of the link itself
setFeedPrivate(id: string, isPrivate: boolean): Promise<void>;
setFeedFullPage(id: string, fullPage: boolean): Promise<void>;
setFeedInterval(id: string, interval: Interval | null): Promise<void>;
folders(): Promise<TreeNode[]>;   // { type: "folder", id, name, children } | { type: "feed", id, feedId }
createFolder(parent: string | null, name: string): Promise<string>;
renameFolder(id: string, name: string): Promise<void>;
moveNode(id: string, folder: string | null, before: string | null): Promise<void>;
removePlace(id: string): Promise<void>;
removeFolder(id: string): Promise<void>;
restoreFolder(id: string): Promise<void>;                 // `not_found` after the app was closed
articlesIn(list: ListId, cursor: string | null): Promise<ListPage>;   // { type: "folder" | "feed", id }. Its first page has a `moment`
doneAll(list: ListId, moment: string | null): Promise<{ at: string; count: number }>;
undoDoneAll(at: string): Promise<void>;
renameFeed(id: string, name: string | null): Promise<void>;
unread(): Promise<{ feeds: Record<string, number>; folders: Record<string, number>; unchecked: number }>;
```

`ArticleView` gains `sources: { title, discussion: string | null, points: number | null }[]`. A card gains `feeds: string[]` and `done: boolean`. `FeedInfo` loses `unread`, and gains `private`, `fullPage`, `canLoadPages`, `interval`, `checkedEvery` in minutes, `pausedUntil`, `ownTitle`, `named`, `atHome` and `host`. `ErrorCode` gains `"not_opml"`, `"not_allowed"` and `"too_soon"`. `Superseded` becomes `unknown`: the UI drops the answers of older searches itself. `pausedUntil` is `null` when `is_paused` says that the pause is over, though core still gives it. The UI never sends or receives a path.

**What is missing in the reader.** In `ArticleView`, `missing` takes the place of `onlyPictures`, and is `null` exactly when `pageError` is. `PageError` gains `"unusable"`, for an article with `page_unused`. The first that applies:

| `missing` | When |
|---|---|
| `article` | What is shown is an excerpt |
| `update` | The feed gives an excerpt, and an older full page is shown because the new one could not be loaded |
| `pictures` | The feed's whole text is shown, without the pictures that it left out |
| `page` | The feed's whole text is shown, though "Always load the full page" is on |

---

### Task 1: Contracts, schema and split

**Files:** Create `store/sql/008_sources.sql`, `store/{merge,search,folders,position,lists,counts,schedule,address}.rs`, `extract/words.rs`, `search.rs`, `opml.rs`, `starter.rs`, the eight source files, `pipeline/{mod,subscribe,refresh,page,pace}.rs`; modify `sources/{mod,feed}.rs`, `store/{mod,feeds,articles,migrations}.rs`, `settings.rs`, both `Cargo.toml`, `Cargo.lock`, `crates/desktop/{build.rs,capabilities/main.json,src/{api,commands,lib,view}.rs}`, `ui/src/api/`, `desktop/src/backend.rs`, `ui/src/feeds/FeedRow.tsx`, which takes the unread count from `unread()`, `ui/src/reader/{Article.tsx,reasons.ts}`, which take `missing`, new `ui/src/home/useUnread.ts` and `ui/src/api/sample-folders.ts`, the three locale files. Test: `tests/contract.rs`. Also adds the dependencies `quick-xml` and `tauri-plugin-dialog`, so that no later task changes `Cargo.lock`. The plugin is not registered; `use tauri_plugin_dialog as _;` in `lib.rs` goes when Task 10 uses it.

**Interfaces:** Produces everything under "Contracts". A source file starts as a type whose `resolve` gives `None` and `reads` gives `false`. A new command answers `unknown`, except `unread`. The table of `missing` is in `view.rs` already, with a test for each row. The sample API gives plausible data for each new call, so Tasks 11 to 13 need no Rust.

Migration 008:

```sql
ALTER TABLE feed ADD COLUMN no_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item ADD COLUMN discussion TEXT;
ALTER TABLE item ADD COLUMN points INTEGER;

-- When the user added the feed, also when it was removed before. Null for feeds from before this.
ALTER TABLE subscription ADD COLUMN added_at TEXT;
-- Null until the user decides: then the address tells.
ALTER TABLE subscription ADD COLUMN private INTEGER;
ALTER TABLE subscription ADD COLUMN full_page INTEGER NOT NULL DEFAULT 0;
-- What the user or an imported file calls the feed. Null for the feed's own title.
ALTER TABLE subscription ADD COLUMN name TEXT;
-- How often to check the feed. Null for the choice of the app, which is in `setting`.
ALTER TABLE subscription ADD COLUMN check_interval TEXT;
-- Whether the article was already old when the user added its feed. It is no news then.
ALTER TABLE item_state ADD COLUMN is_old INTEGER NOT NULL DEFAULT 0;

-- Folders may stand in each other. No parent is the top level.
CREATE TABLE folder (
    id         BLOB PRIMARY KEY,
    parent_id  BLOB REFERENCES folder (id),
    name       TEXT NOT NULL,
    -- Digits of a fraction, from 0-9A-Za-z. Shared by the folders and feeds beside each other.
    position   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;
CREATE INDEX folder_by_parent ON folder (parent_id);

-- Where a feed stands: once in each folder at most. No folder is the top level.
CREATE TABLE folder_feed (
    id         BLOB PRIMARY KEY,
    folder_id  BLOB REFERENCES folder (id),
    feed_id    BLOB NOT NULL REFERENCES feed (id),
    position   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    device_id  BLOB NOT NULL,
    deleted_at TEXT
) STRICT;
-- Deleted places do not count, or a feed could not move back to where it was.
CREATE UNIQUE INDEX folder_feed_once ON folder_feed (ifnull(folder_id, x''), feed_id)
    WHERE deleted_at IS NULL;
CREATE INDEX folder_feed_by_feed ON folder_feed (feed_id);

-- The feeds that are there stand at the top level, by name. Letters outside ASCII come last. The
-- IDs are those of the subscriptions, which are UUIDv7 and unused in this table.
INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
SELECT
    subscription.id, NULL, feed_id,
    printf('%08dV', row_number() OVER (ORDER BY title COLLATE NOCASE, feed.id)),
    updated_at, device_id
FROM subscription JOIN feed ON feed.id = feed_id;

-- Local only: never synced.

-- The host and port on a private network that the user confirmed for a feed, on this device.
CREATE TABLE allowed_host (
    feed_id BLOB PRIMARY KEY REFERENCES feed (id) ON DELETE CASCADE,
    host    TEXT NOT NULL,
    port    INTEGER NOT NULL
) STRICT;
-- The automatic interval, measured from the dates of the last posts.
ALTER TABLE fetch_state ADD COLUMN interval_s INTEGER;
```

Each row has one update time. When two devices change different things of one feed, only the later change is kept after a sync. When two devices import the same file, both sets of folders are there. Both are for the phase of the server.

- [x] **Step 1:** Write failing tests: a version 7 database with feeds, articles, picks and states opens, and all of them read back the same; its feeds, also a removed one, each have one place at the top level, by name; two live places of one feed in one folder, or at the top level, are refused by the index, and a live one beside deleted ones is not; a place moves onto one that was deleted; `set_fetch_state` keeps the interval; `added_at` is set when a feed is added, also again, and not by `restore_feed`; a permission in `allowed_host` goes when the feed is added again; `restore_feed` keeps a feed's places, name and options, and `add_feed` of a removed one clears them; the settings of a version 7 database give `Automatic`, and so does an unknown name; new points on an unchanged entry are stored and the answer is still `Unchanged`; `Sources::built_in().of(url)` gives `feed` for an unknown address; a feed with `<generator>Substack</generator>` has `no_pages`.
- [x] **Step 2:** Write failing tests for `looks_private`. True: `https://u:p@a.example/feed`, `?token=x`, `?auth=x`, `?key=x`, `?feedToken=x`, `/feed/private/x`, and a path segment of 20 or more characters that mixes letters and digits without a hyphen. False: `https://blog.example/feed.xml`, `/2026/12/a-long-title-with-many-words`, and `https://www.youtube.com/feeds/videos.xml?channel_id=…`, which stays an ordinary feed.
- [x] **Step 3:** Write failing tests for backups, in `store/migrations.rs`: after a migration that worked, only the backup that it made and the one with the highest other version are left, also when there are two higher ones from before the user went back to an older copy; after one that failed, all are. Beside `feedstone.db`, none of these is touched: `feedstone.db.v5.backup.old`, `other.db.v5.backup`, `feedstone.db.v05.backup`, `feedstone.db.v.backup`, `feedstone.db.v5.backup.partial`, a folder and a symbolic link with the exact name. A file that cannot be deleted does not keep the app from opening.
- [x] **Step 4:** Run `cargo test -p feedstone-core --test contract` and `--lib migrations`. Expected: FAIL to compile.
- [x] **Step 5:** Implement. A backup is `<name of the database>.v<number without leading zeros>.backup`, a regular file in the same folder. Points and the discussion stay out of the fingerprint. For the feed's comments link, `feed-rs` gives `LinkTarget::Comments`. An item without one has no discussion.
- [x] **Step 6:** Split `pipeline.rs` in a commit of its own that only moves code.
- [x] **Step 7:** Run every test of both crates and of `ui/`, clippy, `cargo deny check` and `scripts/check-rules.sh`. Expected: PASS, and the tests of 1a and 1b unchanged except for new fields.
- [x] **Step 8:** Commit `feat: add version 2 of the source contract`.

### Task 2: Sources made from a link

**Files:** `sources/{bluesky,mastodon,github,substack,medium}.rs`; test `tests/link_sources.rs`, with small handwritten answers in the shape of the real ones.

**Interfaces:** Consumes `Source`, `FeedSource::parse`. Produces the types `Bluesky`, `Mastodon`, `GitHub`, `Substack`, `Medium`.

- [x] **Step 1:** Write failing tests for `resolve`:

| Link | Result |
|---|---|
| `bsky.app/profile/bsky.app`, also with `/post/x`, or a `did:plc:…` | `Feed(…/profile/<name>/rss)` |
| `any.example/@name`, also with `/<digits>` for a post | `Feed(https://any.example/@name.rss)` |
| `any.example/tags/rust` | `Feed(https://any.example/tags/rust.rss)` |
| `any.example/@name@other.example`, also with `/<digits>` | `Feed(https://other.example/@name.rss)` |
| `github.com/rust-lang/rust`, also `/releases/tag/1` or `/issues` | `Feed(…/rust-lang/rust/releases.atom)` |
| `github.com/rust-lang`, `/topics/rust`, `/settings/x` | `None` |
| `name.substack.com`, also with `/p/post`, or `open.substack.com/pub/name`, also with more behind it | `Feed(https://name.substack.com/feed)`. The name is one plain label, and none of those below |
| `substack.com/@name` | `None`, and not taken for Mastodon |
| `youtube.com/@name`, also with `www.` or `m.` | `None`, and not taken for Mastodon: it stays an ordinary link |
| `github.com.evil.example/a/b`, `evilsubstack.com` | `None` |
| `medium.com/@ev`, `/tag/rust`, `/some-publication/post-1a2b` | `Feed` at `/feed/@ev`, `/feed/tag/rust`, `/feed/some-publication` |
| `ev.medium.com` | `Feed(https://ev.medium.com/feed)` |
| `github.com/o/r/commits/main.atom`, `/o/r/releases.atom`, `/o/r/tags.atom` | `None`: it is a feed already |
| `api.substack.com/feed/podcast/1/private/<token>.rss`, `name.substack.com/feed` | `None`, the same. `api`, `www`, `open` and `support` are no publications |
| `medium.com/feed/@ev`, `ev.medium.com/feed` | `None`, the same |
| `any.example/@name.rss`, `/tags/x.rss`, `bsky.app/profile/x/rss` | `None`, the same |
| `github.com/o/r/raw/…`, `/releases/download/…`, `/releases/latest/download/…`, and whatever is no known page of a repository | `None`: a file may be a feed |
| A path that ends in `.atom`, `.json`, `.rss` or `.xml`, or a query with `format` or `feed`, on Mastodon and, behind the repository, GitHub | `None`: it may be a feed |
| The same endings on Substack and Medium | `None`, too. A query says nothing there: `medium.com/@ev?format=json` gives the feed of `@ev`, because anything else is a page, which must not be asked |

- [x] **Step 2:** Write failing tests for the answers: Substack and Medium set `no_pages`; a cut Substack post is an excerpt; a GitHub release named `1.101.0` gets the title `rust 1.101.0`, and one that already names the project stays; Bluesky's date `18 Dec 2026 18:27 +0000` is exact; a post there is never an excerpt, also when it ends in `…`, and has `no_pages`; script in any title or description comes out as text. Test through `Sources::built_in()` that each of the five gets its links, Mastodon on any host too: a source that is missing there breaks no other test.
- [x] **Step 3:** Run `cargo test -p feedstone-core --test link_sources`. Expected: FAIL.
- [x] **Step 4:** Implement. Hosts are compared whole, never by their end, except for `.substack.com` and `.medium.com` with the dot.
- [x] **Step 5:** Run again. Expected: PASS. Commit `feat: follow profiles, publications and releases by link`.

### Task 3: arXiv, Hacker News and podcasts

**Files:** `sources/{arxiv,hacker_news,podcasts}.rs`; test `tests/special_sources.rs`.

**Interfaces:** Produces the types `Arxiv`, `HackerNews`, `ApplePodcasts`, and for Task 10:

```rust
pub struct FoundPodcast { pub title: String, pub author: String, pub feed: Url }
pub fn search_request(text: &str, country: &str) -> Option<Request>;   // None for empty text
pub fn read_results(answer: &Response) -> Result<Vec<FoundPodcast>, SourceError>;
```

- [x] **Step 1: arXiv.** Write failing tests: `arxiv.org/list/cs.CL/recent` and `/list/cs.CL/new` resolve to `https://rss.arxiv.org/rss/cs.CL`; `arxiv.org/abs/2203.01250` gives `None`; `oai:arXiv.org:2203.01250v1` and `…v3` give the key `arxiv:2203.01250`; an entry whose description says `Announce Type: replace` or `replace-cross` is left out; `new` and `cross` stay, without that first line in their text; a feed without entries, as at weekends, is a feed; `gap()` is 3 seconds. The abstract is the text of the article, so arXiv sets `no_pages` and no entry with text is an excerpt. Abstracts are plain text: `$a<b$` stays, and "Abstract: " at their start goes away. The feeds of the API and of authors name a paper by its address, `http://arxiv.org/abs/2203.01250v1`, and give the same key. Each author has a name of their own, with letters for the usual accents of TeX, and replaced papers do not count for the limit of 500 items.
- [x] **Step 2: Hacker News.** Write failing tests: `news.ycombinator.com/`, `/news` and `/rss` resolve to `https://news.ycombinator.com/rss`; `/item?id=1` gives `None`; the key is the number in the comments link, and that link is the `discussion`; an item whose link is its own comments page, such as "Ask HN", has no `discussion` from `FeedSource`, so the number comes from `link` and that becomes the `discussion`; the text "Comments" is dropped, so the item is an empty excerpt; `more` asks `https://hacker-news.firebaseio.com/v0/item/<n>.json` for at most 30 items, 100 KB each; the answers are matched by their `id`, in any order; an answer that is `null`, has `"score": "x"`, −5 or 10^12, or an ID that was not asked for, changes nothing; a comments link on another host gives no request.
- [x] **Step 3: podcasts.** Write failing tests: `podcasts.apple.com/us/podcast/x/id527522523` resolves to `Ask(https://itunes.apple.com/lookup?id=527522523&entity=podcast)`; a result without `feedUrl`, or with one that is not http or https, is left out; no results give `NotAFeed`; a search keeps 100 characters of text, asks for `media=podcast&entity=podcast&limit=25`, takes a country of two letters or else `US`, and reads at most 1 MB; `&limit=200` inside the text is escaped; titles are plain text of at most 500 characters; artwork addresses are never read.
- [x] **Step 4:** Run `cargo test -p feedstone-core --test special_sources`. Expected: FAIL. Implement, run again. Expected: PASS.
- [x] **Step 5:** Commit `feat: add arXiv, Hacker News and podcast search`.

### Task 4: One function for a whole refresh

**Files:** `pipeline/{mod,landing,refresh,subscribe,pace}.rs`, `store/{schedule,settings,address}.rs`, `settings.rs`, `sources/feed.rs`, `crates/desktop/src/{refresh,backend,updates}.rs`; test `tests/refresh.rs`. Also remove the test `until_task_4_…` from `tests/contract.rs`.

**Interfaces:** Consumes `Sources`, `FeedOptions`. Produces `Refresher`, `set_feed_interval` and `settle_address`. The desktop crate keeps only the timer, the local day and the event.

- [x] **Step 1:** Move the tests of `desktop/src/refresh.rs` that need no window to core, against `Refresher`: at most 6 at once; a panic stops no other feed; offline detection with 3 probes; a server's pause holds on request; two refreshes never run at once; the day on which it began is closed. Two things work already, but no test notices when they break: with an important feed, `Refresher::refresh` closes the day, and it calls `news` when articles arrive.
- [x] **Step 2:** Write failing tests, with a source of the test that points to `wiremock`:
  - A source with a gap of 300 ms and seven feeds, each on a server of its own: its requests are at least 300 ms apart and never overlap, while six other feeds run at the same time. Subscribing waits its turn too.
  - The answers to `more` are used; when they fail, the items are saved without them.
  - A link resolved by a source other than `FeedSource` that gives 404 or no feed is tried again as an ordinary link. An address of a YouTube feed is read by `FeedSource`.
  - A feed with `allowed_host` reaches that host and port. Another feed that redirects there gets `BlockedAddress`. The permission covers no second private host.
  - "Automatic": posts 2 hours apart give 30 minutes; 10 minutes apart 15 minutes; a week apart 24 hours; fewer than 3 dates 30 minutes; dates in the future do not count; a 304 keeps the last interval.
  - The order: a feed on `H1` in an app on `H24` is checked after 1 hour; a feed on `Automatic` in an app on `H24` by its posts; without a choice of its own, after 24 hours. With `M15`, `Retry-After: 7200` gives 2 hours, also when the user refreshes, and a 500 gives 30 minutes, then 1 hour. `checked_every` stays 15 minutes meanwhile, and `paused_until` tells of the pause.
  - Changing the choice of the app from `H24` to `M15` makes a feed due within 15 minutes, but not one that is paused or failing, nor one with its own choice. From `M15` to `H24`, `next_at` stays.
  - A feed whose stored title is empty, as after an import, takes its title and site from its first answer, with `fill_feed`, and its name stays. Later answers change neither, as today. `fill_feed` comes before `save_items`, so that search knows the first articles by that title.
  - 100 feeds whose servers never answer, with a time limit of 1 second, and 60 that work: those that work are asked first. A refresh that the user asks for in the middle begins after the round that runs, the day is closed before the 100 are through, and each is asked once.
  - 20 feeds on one host: never more than 2 requests at a time there, also for `more` and for `load_full` from another task, and at most 4 of them in a round. Feeds on other hosts do not wait for them. A page goes before the feeds that wait. With a time limit of 1 second and a host that never answers, each request fails 1 second after its turn, not after it began to wait. Images of that host load at once.
  - `settle_address`: `http` that redirects to `https` changes the address; when that is a feed already, it gets the places, the importance and a missing name, in both orders of fetching; the same for a last slash. Nothing happens for another host, another path, a port that is not the usual one, `https` to `http`, or two addresses without a redirect. Pasting the other spelling of a feed gives the feed that is there. It calls `search::renamed` for a feed that it gives a name.
- [x] **Step 3:** Write a failing test for memory: in a feed of 30 items, each `<li>a` repeated to 330 KB, the items after the 80 MB are used have no blocks, still have their title, link and date, and keep their keys when it is read again.
- [x] **Step 4:** Implement. `save_settings` and `set_feed_interval` set `next_at` to the earlier of what it is and now plus the interval in use, only for feeds without failures or a pause. `Pace` holds the gap for each source ID. An allowed host gets a `Fetcher` of its own, made for that one feed. In `Channel::item`, convert nothing when `*room` is under 1,000 bytes.
- [x] **Step 5:** Measure the peak memory of that feed in a release build, as in the memory report, and write it in the commit. Expected: about 220 MB instead of 632.
- [x] **Step 6:** Run every test of core and of the desktop crate. Expected: PASS. Commit `feat: refresh all feeds from core`.

### Task 5: Merging and old articles

**Files:** `store/{merge,articles,states,home,feeds,images,counts}.rs`, `extract/{metadata,choose}.rs`, `store/sql/009_merge.sql`; test `tests/merge.rs`. Also remove the test `until_task_5_…` from `tests/contract.rs`. Add to `BACK_TO_VERSION_4` in `tests/common/mod.rs` what takes back 009.

**Interfaces:** Produces `merge::place`, `Article::no_pages`, `Article::full_page`, `merge::lead`, `merge::shown` and `merge::backlog`. Every method of `Store` that takes an article's ID accepts that of any member and acts on its lead.

**How it works.** Each feed keeps its own article, exactly as in 1a, so `save_one` still never matches another feed. Articles that lead to the same page form a group. The oldest is the lead, by `first_seen` and then ID. Its row holds what lists show, and the user's states belong to it.

```sql
-- Where the article leads, as compared between feeds. Null until it was worked out, '' for none.
-- With '!' before it, an edit of the entry led there, and the article joined no story since. When it
-- does, it brings neither "read" nor "done", or a hostile feed could close the stories of others.
-- '?' before all of that is the place from before a change, until the new one is worked out.
ALTER TABLE article ADD COLUMN page_key TEXT;
-- The article that stands for this one in lists. Null for one that stands for itself.
ALTER TABLE article ADD COLUMN lead_id BLOB REFERENCES article (id);
-- Of a lead: the member whose content is shown. Null for its own.
ALTER TABLE article ADD COLUMN shown_id BLOB REFERENCES article (id);
-- Where the content came from. Of a feed, the site that answered, without the path, which may be
-- private. Only on a host that many people share, the first part of the path names the site too. Of a
-- page, its final address. Null for what was saved before.
ALTER TABLE article_content ADD COLUMN origin TEXT;
CREATE INDEX article_by_page ON article (page_key);
-- Without the leads. Otherwise SQLite would use it for them, and sort all of them for each list.
CREATE INDEX article_by_lead ON article (lead_id) WHERE lead_id IS NOT NULL;
-- For the lists, which show only leads.
CREATE INDEX lead_by_date ON article (sort_date DESC, id DESC) WHERE lead_id IS NULL;

DROP VIEW article_card;
-- An article as shown in a list, once for each group. A migration that rebuilds one of its tables
-- must drop it first.
CREATE VIEW article_card AS
SELECT
    article.id,
    title,
    coalesce(
        site_name,
        -- The newest item is the one its feed uses now.
        (SELECT feed.title FROM item JOIN feed ON feed.id = feed_id
         WHERE item.article_id = ifnull(article.shown_id, article.id)
         ORDER BY item.id DESC
         LIMIT 1)
    ) AS site,
    (SELECT name FROM article_author
     WHERE article_author.article_id = article.id
     ORDER BY position
     LIMIT 1) AS author,
    sort_date,
    first_seen,
    read_at IS NOT NULL OR ifnull(is_old, 0) AS read,
    done_at IS NOT NULL AS done,
    saved_at IS NOT NULL AS saved,
    -- Asked before the feeds, so that Home is quick when everything is done.
    NOT EXISTS (
        SELECT 1 FROM item_state AS closed
        WHERE closed.article_id = article.id AND closed.deleted_at IS NULL
            AND (closed.done_at IS NOT NULL OR closed.is_old)
    ) AND EXISTS (
        SELECT 1 FROM article AS member
        JOIN item ON item.article_id = member.id
        JOIN subscription USING (feed_id)
        WHERE (member.id = article.id OR member.lead_id = article.id)
            AND subscription.deleted_at IS NULL
    ) AS on_home,
    NOT ifnull(is_old, 0) AND EXISTS (
        SELECT 1 FROM article AS member
        JOIN item ON item.article_id = member.id
        JOIN subscription USING (feed_id)
        WHERE (member.id = article.id OR member.lead_id = article.id)
            AND subscription.deleted_at IS NULL AND important
    ) AS important
FROM article
LEFT JOIN item_state ON item_state.article_id = article.id AND item_state.deleted_at IS NULL
WHERE article.lead_id IS NULL;
```

The two indexes decide whether Home is quick. With `article_by_lead` over all rows, Home took 496 ms with 100,000 articles; with these it took 1 ms. When everything is done, it takes about 110 ms, and today 410.

**The key.** The item's link, or, once its page was loaded, `final_url`. The page's canonical link replaces it only on the same site as `final_url`. The key ignores the scheme, `www.`, a last slash, tracking parameters, and Medium's `source=rss-…`. A link with a fragment has no key, also after its page was loaded: `#comment-7` is one comment and not the article, and `#!/a` is a page that only a script shows. Only fragments that tell where a reader came from are ignored: `#rss`, `#atom-…`, `#utm_…` and `#xtor=…`. The first page of a site has no key, and a canonical link to it is ignored. `page_key` in `extract/metadata.rs` does most of this already. Add only Medium's parameter and the rule for first pages, and leave `normalize_link` as it is, because stored links were made with it.

**Joining.** `place` runs after the whole document is saved, so the order inside it does not matter. It works out the keys, and then, for each key of that feed: with one article of the feed, it joins the group with that key; with two or more, all of that feed's articles leave it. Only the feed that is joining is looked at, so a feed that lists a link twice keeps itself out and nobody else. What the user did stays with the story: an article that leaves, for whatever reason, takes no saved, read or done along, and no pick. When it was the lead, the next oldest becomes it, and gets the states and the picks of the day. An edit of an entry does not leave a group, except when its link comes to lead elsewhere: then the others go with it only if the address of its feed is on the site of both the old and the new key, and that site answered, or if they have the same link and its page was loaded. Otherwise it leaves alone, because a hostile feed could join the stories of two newspapers by editing its link. A page counts for the key, and for who is trusted, only while the entry has the link that it was loaded for. An article whose link was edited does not bring "read", "done" or a pick into the story that it joins, unless the address of its feed is on the site of that story, and the site answered; "saved" it does, so that it is never lost. `may_finish` in `store/merge.rs` is the one rule for this, also for a group that moves as a whole and for two addresses that merge. This holds whenever the story arrives, after a crash, and when a page load joins them, so `page_key` remembers the edit with a `!` until the article joins a story. One that was never edited brings its states, also through a page load. When a link changes, the same write puts a `?` before the old place in `page_key`, so that `place` works it out again, or `catch_up` after a crash. The place that an article left is settled too: when a feed listed a link twice and one of the two moved, the other one joins. Two groups that turn out to be one join under the older lead. If the app is closed between saving and `place`, `catch_up` finds the articles that wait for a key. It settles each key once in a call, and passes damaged articles.

**Content.** Each member's own content is chosen between its feed and its page as today, including `with_pictures`. Among the members, the first that exists: a member whose text came from the site of the key, with full text or a loaded page; any member with a loaded page, showing the page alone; such an own-site member with an excerpt; the lead, marked as an excerpt whatever its feed says. Where a text came from is stored with it, in `article_content.origin`, when it is saved. `keep_longer_text` keeps a longer text from before only when the old and the new origin are the same host, by `http` or `https`; otherwise the new version replaces all of the old one. If only the text stayed, a hostile feed could redirect to the newspaper first, and then put a false title and image on the newspaper's text. On a host that many people share, "the site" is only the pages of one of them, because everybody can put a file there that is a feed: a list of such hosts in `extract/metadata.rs`, and `/~name` on every host. There `origin` keeps the first part of the path too. For a shared host that is not in the list, all of it counts as one site: a known limit. What the feed says about its site never counts, nor does `moved_to`: a feed could serve a false text first and redirect to the newspaper later. For text from before migration 009, the site is that of the feed's address if the feed has no `moved_to`, and otherwise unknown.

**Pages.** When a member from the site of the story has `no_pages`, no page is loaded for the group, or Hacker News would be a way around it. A member from elsewhere has no say: any feed can name Substack as its generator, and would keep the page away that shows how false its text is. Nor does a removed feed. Alone, an article follows its own feed. When any member has `full_page`, the page is loaded. Beside a whole text of the feed, it is shown only when it has every line of the feed, whole and in the same order: `has_lines`, as for pictures, but without counting pictures. Otherwise the feed's text stays, and `page_unused` says so. Such a feed is often cut in the middle of a line, so for `full_page` only, the last line of the feed may be the beginning of a line of the page. The cut may be inside a word but not inside a number: "12" is not the beginning of "120". Every line before it is compared whole. Since Task 6, one line of such a feed may be several of the page. For pictures the last line stays strict too, because that feed says it is whole. Beside an excerpt, the more complete one is shown, as today.

**Old articles** follow "Old articles" above. In a group, `is_old` holds only when it does for all members. The lead does not remember that it was old by itself, so an old article that was in a story with news is unread after they part. That is accepted.

- [x] **Step 1:** Write failing tests for grouping, each with the feeds in both orders:

| Case | Result |
|---|---|
| A blog's feed and Hacker News, same link but for `utm_source`, `www.` and a last slash | One card, both sources listed |
| Ten episodes of one podcast with one link, and Hacker News with the same link | The episodes stay apart, also when the second one comes days later |
| A hostile feed that lists the link of a merged story twice | The others stay merged |
| Two feeds that link to `https://a.example/` | Two cards |
| A shortened link whose page ends at the other's address | One card after the page is loaded |
| A page on `evil.example` whose canonical link is on `news.example` | Not merged |
| `?id=1` and `?id=2` | Two cards |
| The same entry in two arXiv categories | One card |

- [x] **Step 2:** Write failing tests for content: with the newspaper's feed and a hostile feed with a longer, false text, title, text, image, authors and tags are the newspaper's, whichever arrived first; with only the hostile feed and Hacker News, the article is an excerpt, and after the page is loaded nothing of the hostile text is left; a hostile feed that names `news.example` as its site gains nothing; one that serves a false text and then redirects once to the real feed of `news.example` gains nothing, also after a 304 and with a longer text; nor does one that redirects to the real feed first, and then serves the same link and date with a false title and image and a short text: nothing of the old version is left, and the newspaper's own is shown; a feed that cuts its own text later keeps the longer one, also after it moved from `http` to `https`; with Hacker News and a Substack on its own domain, no page is loaded; `full_page` shows a page that has every line of the feed and more, also without pictures; also when the last line of the feed is cut between two words or inside a word, but not when the cut is inside a number, when an earlier line is cut, or when the last line differs before the cut; for pictures a cut last line keeps the text of the feed; with one line missing, changed or in another place, and when extraction failed, the feed's text stays; `page_unused` is true for a page with a line missing, and for one without pictures when the feed left some out, and false when the feed changed since; removing the newspaper's feed keeps its text. No test notices yet when these break, so write one for each: `save_items` gives `place` the unchanged articles too, `save_page` calls it, `origin` of a real refresh is stored, and `full_page` of a removed feed does not count.
- [x] **Step 3:** Write failing tests for states: read in one, saved in the other, done in a third give all three; the older time is kept; a pick of the day follows to the lead, once, and to the next lead when the lead leaves; images of a saved article stay after cleaning; a call with the ID of a member changes the lead; reading it lowers the unread count of both feeds; an article from an important feed and another is important; `KnownItem::kinship` sees that a member is saved when its lead is.
- [x] **Step 4:** Write failing tests for old articles: published 8 days before the feed was added, 6 days before, and without a date in the first and in the second answer; the newest one of the first answer, with an old date and without any; the same old date in the second answer; a feed that answers for the first time 3 weeks after an import; a feed that was removed and added again; an old one is shown as read, is neither in Home nor picked for the day, and is not counted; one that Hacker News also has today is in Home. And for the daily limit of all feeds: when 2 GB came in, a feed may still add 250 KB, the rest comes in later, and nothing is deleted. The sum of the day is read once for each document.
- [x] **Step 5:** Write failing tests for old data: a version 8 database with 1,000 articles, 100 of them twice, is merged by repeated `catch_up(200)`; stopping after any call and opening again continues; running it twice changes nothing; an entry whose link changed just before a crash gets its new key.
- [x] **Step 6:** Run `cargo test -p feedstone-core --test merge`. Expected: FAIL. Implement. `update_lists` writes a lead's row from the member that is shown, with the newest `sort_date` of all members.
- [x] **Step 7:** Run `cargo test -p feedstone-core`, and the release test of Home, now with 100,000 articles, as it is and with everything done. Expected: PASS within 200 ms. The search for picks starts from the important feeds, or it reads every article when none is left.
- [x] **Step 8:** Commit `feat: show a story once, with all its sources`.

### Task 6: Full pages

**Needs Task 5 merged.**

**Files:** `pipeline/page.rs`, `extract/words.rs`; test `tests/pages.rs`. Also remove the test `until_task_6_…` from `tests/contract.rs`.

- [x] **Step 1:** Write failing tests for `needs_page` and `load_full`: never for an article with `no_pages`, nor for a link on `substack.com`, `*.substack.com`, `medium.com` or `*.medium.com` from any feed, which answers `PagesNotAllowed`; as today when the feed gave an excerpt or left out pictures; always with `full_page`, but not again while its page is up to date, also when that is not used; a page keeps the final address in `origin`. `load_full` waits for its turn: while two requests to a host run, it sends none. No test notices yet when it takes none.
- [x] **Step 2:** Write a failing test for `count_words`: Japanese and Chinese count one word for every two characters, so that a feed with 400 characters is not an excerpt for being short. English, Spanish and Portuguese give the same number as before.
- [x] **Step 3:** Run `cargo test -p feedstone-core --test pages`. Expected: FAIL. Implement, run again. Expected: PASS.
- [x] **Step 4:** Commit `feat: load full pages where a feed asks for it`.

A Substack or Medium publication on its own domain is recognised only from its own feed. When only Hacker News leads there, its page is loaded like any other when the user opens it.

**Who may say `no_pages` in a group.** A feed that answered from the site of the story, one that Substack or Medium wrote, wherever its links lead, and one from arXiv for stories on arXiv's own hosts: `is_service` in `sources/mod.rs`. `name.substack.com/feed` redirects to the publication's own domain, but `medium.com/feed/name` answers itself, also when the links lead to a domain of its own, such as `netflixtechblog.com` (both checked on 2026-12-28), and `rss.arxiv.org` links to `arxiv.org`. Whoever publishes on Substack or Medium chooses neither the links nor what the feed says about its pages. On arXiv they can upload any file with a paper, also one that says it is a feed, so arXiv has no say about other sites. A hostile feed that only names the generator does not count. No page may come for such a story, so its text is then shown before that of the lead, which can be Hacker News with none. It is shown as an excerpt, because the service is not the site of the story.

**Adding a link.** On Substack and Medium only addresses of feeds are asked. When the guess of a source finds no feed, its error is the answer, and a link there that no source knows gives `PagesNotAllowed`. A link elsewhere can still end there, such as one of a shortener. Only the answer tells, so the request was made by then, but the page is neither searched for feeds nor saved as that of an article: `check_service` in `pipeline/landing.rs`. Nothing remembers it, so the next opening asks again.

**Feeds that cut their text.** Of 55 real feeds, one was cut without being recognised as an excerpt, Quanta's, and its pages were not used: it writes the start of the article as one line, and then a line that only links to the article. So for `full_page` one line of the feed may be up to 50 lines of the page, and last lines that only link to the article do not count, as long as they have fewer than 8 words together: a sentence in a link is part of the text. When nothing is left to compare, a feed with a picture, a video or audio keeps it, and otherwise the more complete text is shown. A single line of fewer than 8 words has to be a whole line of the page, or "We" would let in a cookie notice that begins with it. A login wall can begin with the whole text of the feed: a page without any picture, video or audio, for a feed that has one, is shown only when it has at least 100 words more or ends a line that the feed cut. A page and a feed with more than 500,000 bytes together are not compared, and the feed's text stays, so that an article never takes seconds to open.

**When an update of the app counts words in another way**, an entry may stop being an excerpt though its feed changed nothing. Its loaded page then stays valid and shown: `save_one` finds out with the fingerprint that the entry had with the old count.

**A page that answers 429 or 503 with `Retry-After`** pauses its host in `Pace`, as a feed does, and the feeds there wait too. While a host wants a pause, opening an article asks for no page there and gives the status 429.

**The gap of a source** does not hold for pages. Only arXiv has one, which its terms ask for its interfaces, and it is about `rss.arxiv.org`. Its own articles load no page, and one that Hacker News links to is a page that the user opens, on another host.

### Task 7: Search

**Files:** `search.rs`, `store/{search,mod}.rs`, `store/sql/010_search.sql`; test `tests/search.rs`. Also remove the test `until_task_7_…` from `tests/contract.rs`. Add to `BACK_TO_VERSION_4` in `tests/common/mod.rs` what takes back 010, and remove `#[expect(dead_code)]` from `articles::read`.

**Interfaces:** Produces `Query::parse(text: &str) -> Option<Query>` (`None` when nothing is left to search), `search::fold(&str) -> String`, `Store::search`, `search::index(tx, lead)`, `search::renamed(tx, feed)`, and `search::backlog`.

```sql
CREATE TABLE search_row (
    id         INTEGER PRIMARY KEY,
    -- Without a cascade, so that code that deletes an article and forgets the index fails at once.
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id),
    -- Whether the index is out of date for it, as after its feed got another name. It is compared
    -- without the index until it is indexed again.
    outdated   INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX outdated_search_row ON search_row (id) WHERE outdated;
-- Holds no text, only which trigrams a row has. All of it can be made again: a later migration that
-- changes the indexed text marks all rows as outdated.
CREATE VIRTUAL TABLE search_index USING fts5 (
    text, content = '', contentless_delete = 1, detail = none, tokenize = 'trigram'
);
-- The articles from before are compared without the index until it has them. The newest get the
-- lowest numbers, because they are indexed first, and FTS5 is faster when the numbers go up.
INSERT INTO search_row (article_id, outdated)
SELECT id, 1 FROM article WHERE lead_id IS NULL ORDER BY sort_date DESC, id DESC;
```

**How it works.** `fold` makes lower case and removes accents, as the keys of tags do, and composes what is left. Straight and curly quotes and apostrophes are the same, and so are all dashes. Characters that show nothing are left out, as `is_hidden` lists them. Letters that many keyboards lack are found without them: ł as l, ø as o, đ and ð as d, ı as i, ß as ss, æ as ae, œ as oe, þ as th, and the final sigma as any other. The index gets the folded title, authors, tags and text of the lead, and the names of its sources. That is all that could be shown: the texts of the feed and of the page, and the site-wide tags too. What is really shown is compared later, so the index only has to hold enough. Working out what is shown takes up to 34 ms for an article of a large feed, instead of less than 1. A query is split at spaces; words in quotes stay together; all must match. Each term of three or more characters becomes its trigrams, joined with `AND`, each as a quoted FTS5 string. SQLite goes through the articles by date, newest first, and gives those that the index names; it never sorts them, which took up to 2 seconds for a common word. Rust checks each against its folded text until a page of 100 is full. The index also has each distinct word of one or two letters once more, filled up to three characters with U+0001, so that a rare one such as "UE" is found in 55 ms and not only among all articles with "que". It grew by 6 percent. A short term of a script without spaces between words adds no condition to SQL. In scripts that separate words it must be a whole word. Korean does not count as one, because it joins particles to its words. The check stops after 2 seconds and gives what it has. `next` is then the last article that was checked, not the last one found, so that the next page goes on from there. The time is only checked between articles. What SQLite does before the first one is not limited: ten common words once took 3.2 seconds on a busy Mac.

**Connections.** `Store` gets two more connections that can only read, one for searches and one for `unread`, so that opening an article never waits for them. A new search interrupts the one that runs, which answers `Superseded`, and the UI ignores that.

**Names.** Articles are found by the name of their feed that is shown now: the user's name, else the title of the feed. `search::renamed(tx, feed)` only marks the lead of every article of the feed as outdated, 31 ms for 5,000 articles. `backlog` indexes them again in small steps, which end after 20 ms of indexing or the number of articles that was asked for, with at least one done. Until then a search compares them without the index, so they are found by their text and by the new name at once, and never by the old one. So `catch_up` is needed whenever something was marked, not only at the start: after a refresh, a subscription, a rename and a settled address, and now and then, for an index that was damaged. The caller asks for at most 50 articles, so that Home does not wait long. `add_feed` and `set_feed_name` call `renamed` only when the name that is shown changed. Task 9 calls it in `add_outlines` for a feed that comes back.

**Libraries from before.** 010 enters every article in `search_row` as outdated, the newest with the lowest number. So all are found from the start, only slower, and `backlog` indexes them by number: the newest first, and faster for FTS5 than downwards. A rare word may then need several pages of 2 seconds, and the first ones can be empty with a next one. That is not "no results": the UI has to go on with the next page and say that it still searches.

**Rebuilding.** All of the index can be made again from the stored articles. A later migration that changes the indexed text or `fold` marks all of `search_row` as outdated, and `backlog` does the rest. Until then everything is still found, only slower. The same happens when SQLite says that the content of the index is damaged (`SQLITE_CORRUPT_VTAB`), while saving, searching or catching up: the index is emptied once and the work done again. Damage to the file itself has another code and stays an error. An article cannot be deleted while it has a row in `search_row`: code that deletes one has to remove it from the index first.

**Groups.** A story is found once, by its lead: by the titles and texts of all its articles, by the authors and tags that are shown, and by the names of all its feeds. The text of an article is what it would show if it stood alone, so words of a page that an edit replaced, or of a feed's text that a page replaced, find nothing. What the story shows counts too, as it can show a page that its article would not show alone. So a false text of a hostile feed can make a newspaper's story be found, but what is shown stays the newspaper's. It is found while one of its feeds is followed, or when it is saved. `search::index` for an article that is no lead takes it out of the index and indexes its lead; `index_all` does that for several, with each lead once. `place` gives each article that joins or leaves a group, and each lead whose group or key changed, and its caller passes them on: to `index_all` after a page load, and to `mark` after a refresh, in `merge::backlog` and in `settle_address`, where hundreds can come together at once: `search::backlog` indexes them later, and until then they are found without the index. A damaged row is passed, and stops neither a search nor the indexing nor a rename. 010 enters only leads, because a library may have groups already when it runs.

- [x] **Step 1:** Write failing tests: `acao` finds `Ação`; `SÃO` finds `são`; `日本語` and `日本` find `日本語の記事`; `AI` finds "An AI model" and not "he said"; `C#` finds `C#`; two words in any order; `"exact words"` only together; a term across two fields does not match; publisher tags and authors are found, site-wide tags are not; a done article is found; one of a removed feed only when saved; a merged article once, also by the name of its second source; an edited article by its new text and not its old; paging gives each once while new ones arrive; a search that runs out of time goes on at the last article that it checked, until all were; an article that joins a group is no longer found by itself, and one that leaves is; while a search runs, `article` answers at once, and a second search ends the first. After `set_feed_name`, also back to no name, after `fill_feed` and after `add_feed` with another title, older articles are found by the new name and not by the old one. A new article, an edited one and one whose page was loaded are found at once: no test notices yet when `save_one` or `save_page` does not call `index`.
- [x] **Step 2:** Write failing tests with hostile input: `"`, `""`, `a" OR "b`, `text:x`, `NEAR(a b)`, `*`, `-x`, `'; DROP TABLE item; --`, a zero byte, 1 MB of text and 10,000 terms never give an error, and are searched as plain text. The query is cut to 200 characters and 10 terms. An article of 5 MB of one letter is indexed within a second in a release build. The tests allow more than the times here, so that they hold on a busy computer, and print what they measured.
- [x] **Step 3:** Write a failing test for old data: a library without index is indexed by `backlog` in steps, the newest first, and articles that are not indexed yet are found too. `catch_up` reaches it once all articles are merged.
- [x] **Step 4:** Run `cargo test -p feedstone-core --test search`. Expected: FAIL. Implement. Use no triggers: the store has `TRUSTED_SCHEMA` off.
- [x] **Step 5:** Add a release test with 100,000 articles: the most common word, one of medium frequency, a rare one and one without results each within 300 ms, a term of two letters within 2 seconds. Record the size of the index. Expected: about half of the text. In a trial in Python, these took 0, 137, 15 and 62 ms. Record how long a rename takes for a feed with 5,000 articles.
- [x] **Step 6:** Commit `feat: search all articles`.

### Task 8: OPML and starter lists

**Files:** `opml.rs`, `starter.rs`, `starter/lists.json`, `examples/starters.rs`; tests `tests/{opml,starter}.rs`.

**Interfaces:**

```rust
pub struct Import { pub outlines: Vec<Outline>, pub skipped: u32 }
pub fn read(bytes: &[u8]) -> Result<Import, OpmlError>;            // NotOpml, TooLarge
pub fn write(outlines: &[Outline]) -> String;
pub struct StarterFeed { pub topic: &'static str, pub language: ReadingLanguage, pub title: &'static str, pub url: Url }
pub fn starter_feeds() -> &'static [StarterFeed];
```

Limits of a file: 5 MB, 32 levels, 20,000 outlines, 5,000 different feeds, 20 KB for one tag, 2,048 bytes for an address, 500 characters for a name, which is cut. What `write` makes from the result is within the same limits. More than 5 MB is `TooLarge`. What exceeds another limit is counted as skipped.

- [x] **Step 1:** Write failing tests for reading: exports in the shape of other readers, with `title` or only `text`, `xmlUrl` in any case, and folders in folders, mixed with feeds, in the order of the file; an empty folder, one without a name, and two with the same name; a feed in two folders is in both; each item of the list "This is not kept"; Windows-1252 and UTF-16; every address is kept as the file has it, also those of the four sources in Task 2 that are feeds already, a private Substack podcast and a YouTube feed; folders and feeds inside the outline of a feed move behind it, in order.
- [x] **Step 2:** Write failing tests with hostile files: ten levels of entities that would expand to gigabytes, and an external entity `file:///etc/passwd`, give no text from either; 100,000 nested outlines, one tag with 100,000 attributes, and a file cut in the middle end within a second, with the feeds that came before; `javascript:`, `file:`, `feed:` and `data:` addresses are skipped; `http://192.168.1.1/feed` is added but its refresh is refused like that of any feed; a title `<img src=x onerror=alert(1)>` stays text; HTML and JSON are `NotOpml`.
- [x] **Step 3:** Write failing tests for writing: what was written is read back equal, for a tree of 32 levels, and with `"`, `&`, `<` and Arabic in the names of feeds and folders; writing twice gives the same bytes; a control character, a line break and U+FFFE in a name are spaces after reading, and never written; no error or log contains an address.
- [x] **Step 4:** Implement with `quick-xml` events. Skip `Event::DocType`, and resolve only the five entities of XML and numeric ones. Keep a stack of open folders instead of calling a function in itself. Check the length of a tag before reading its attributes, because `quick-xml` compares each with all before it.
- [x] **Step 5: starter lists.** Topics: `programming`, `web`, `ai`, `security`, `linux`, `tech_news`, `science`, `space`. Each has 2 to 6 feeds, and at least one in each language, or else the UI says that it has none in that language. Only feeds that publishers offer for reading, with a post in the last 60 days, over https. These answered with a feed on 2026-12-27, and are the start: `blog.rust-lang.org/feed.xml`, `simonwillison.net/atom/everything/`, `blog.cloudflare.com/rss/`, `jvns.ca/atom.xml`, `krebsonsecurity.com/feed/`, `www.theverge.com/rss/index.xml`, `feeds.arstechnica.com/arstechnica/index`, `www.nasa.gov/feed/`, `www.quantamagazine.org/feed/`, `openai.com/news/rss.xml`, `huggingface.co/blog/feed.xml`, `web.dev/feed.xml`, `www.smashingmagazine.com/feed/`, `www.xataka.com/feedburner.xml`, `www.genbeta.com/feedburner.xml`, `hipertextual.com/feed`, `www.muylinux.com/feed/`, `www.microsiervos.com/index.xml`, `diolinux.com.br/feed`, `tecnoblog.net/feed/`, `manualdousuario.net/feed/`.
- [x] **Step 6:** Write tests for the bundled file: it parses, topics are known, addresses are https and unique, none looks private. Write `examples/starters.rs`, which fetches each and prints its newest date and number of items. It is run by hand, never in CI.
- [x] **Step 7:** Run `cargo test -p feedstone-core --test opml --test starter`. Expected: PASS. Commit `feat: import and export feeds, and add starter lists`.

### Task 9: Folders and lists

**Needs Tasks 5, 7 and 8 merged.**

**Files:** `store/{folders,forest,position,lists,counts}.rs`; tests `tests/{folders,lists}.rs`. Also remove the test `until_task_9_…` from `tests/contract.rs`.

**Interfaces:** Consumes `opml::{read, write}` in tests, and `merge::lead`. Produces the functions for folders and lists, `unread`, `add_outlines` and `export` of "Contracts", and:

```rust
/// A position between two others. `None` is the start or the end.
pub(super) fn between(after: Option<&str>, before: Option<&str>) -> String;
/// `count` positions in order between two others, all short: for an import, and for what a removed folder held.
pub(super) fn run_between(after: Option<&str>, before: Option<&str>, count: usize) -> Vec<String>;
```

**From the review of Task 8:**
- `opml::clean_name`, `MAX_NAME` and `MAX_LEVELS` are the rules for every name and level, so `create_folder`, `rename_folder` and `set_feed_name` use them too. Otherwise an export changes what the app shows.
- `read` leaves out a site that `looks_private` or has a login, but `add_feed` and `fill_feed` still store one that a feed itself names. One rule for all of them belongs in the store.
- Only the result of one `read` is sure to fit into a file again. Several imports together can give a feed with a long name thousands of places, and their export can be larger than `MAX_FILE`. Test that, and decide what the app then says: `write` has no way to tell.

- [x] **Step 1: positions.** Write failing tests: `between` sorts strictly between its two, for 1,000 random pairs and for the positions that migration 008 wrote; it never ends in `0`; 1,000 times at the end, or into the same gap, stays under 300 bytes; `run_between` with 10,000 is in order, each at most 8 bytes longer than the two beside it.
- [x] **Step 2: OPML.** First replace `is_own_address` in `opml.rs` with `store::is_spelling_of` of Task 4, so that there is one rule for the spellings of an address; its tests for names and sites must still pass. Write failing tests that import into an empty store and export again: the same outlines for a file with 5 levels, feeds and folders mixed, two folders with the same name, and a feed in three places; also after a first refresh gave the feeds other titles. Importing the same file twice changes nothing, and the second time every feed is `present`. A second file with the same folder adds to it at the end, and moves and renames nothing. A removed feed comes back, only at the places of the file. No imported feed keeps a `next_at`. Without `include_private`, feeds that are marked or only look private are missing, their number is given, and their folder is there.
- [x] **Step 3: changes.** Write failing tests: moving to the start, the end and between two; a move changes one row, or two between equal positions; onto a place that was deleted; a folder into itself, into one inside it, or below level 32, also with what it contains, is `NotAllowed` and changes nothing; an empty name is `NotAllowed`, and one is cut at 500 characters; a feed that moves to a folder where it already stands is there once; its last place cannot be removed; a place of a removed feed shows nowhere, and `restore_feed` brings it back.
- [x] **Step 4: removing.** Write failing tests: what was inside is one level up, where the folder stood and in the same order; a feed that already stands there has one place; Undo brings all of it back, also that second place, but not what the user moved elsewhere or removed since; Undo after the folder above was removed puts it at the top level; no feed is ever unsubscribed; an error halfway changes nothing.
- [x] **Step 5: damaged data.** Write failing tests with rows written by SQL, as sync may bring them: two folders inside each other with a third below them, a deleted parent, 40 levels, equal positions, a position that is empty or `~`, and a feed without a place. `tree` ends, shows every live folder once and every subscribed feed at least once. A feed that is moved into a folder of a former circle is shown there. When sync brings a second live place for a feed and a folder, the one with the lower ID is kept: a function for that is not needed before the server. A place whose ID is not 16 bytes, which migration 008 takes from a damaged subscription, counts as none: its feed is shown at the top level.
- [x] **Step 6: lists.** Write failing tests: a feed gives its articles, old ones too; a folder gives those of its feeds and of the folders inside it, once each, newest first, without what is done and with what is in Priority; an article in a group is there when any member's feed is; paging gives each once while new ones arrive. `done_all` marks exactly what the list has, on all its pages, and `undo_done_all` takes back only that, not what was done before or changed since. `unread` counts a group once in each of its feeds and once in a folder, no old ones and none of removed feeds; `unchecked` falls with each feed that was asked, also when it failed. In a release build with 100,000 articles, 1,000 feeds and 300 folders: each list within 200 ms, for one quiet feed, one busy feed, 50 feeds and all of them, and within 1 second for a large folder whose articles are all older than the newest 2,000; `unread` within 500 ms; `done_all` for all within 2 seconds.
- [x] **Step 7:** Run `cargo test -p feedstone-core --test folders --test lists`. Expected: FAIL. Implement. A list first walks the newest 2,000 articles that are not done, by date, and looks up the feeds of each in a set. When that ends without filling the page, and there are more, it starts from the feeds instead: the leads of all their items, then the page's IDs by date, and only then the cards. In a trial the walk filled the page in 3 ms for 999 feeds, both together took at most 55 ms for the others, and the second part alone took 0.9 seconds for 999 feeds; one query for both took 0.9 to 23 seconds. `unread` reads all pairs of feed and article once, and counts feeds and folders from that in Rust. `add_outlines` removes the fetch state of a feed that comes back, so that it is asked at once and counts as unchecked. A folder of the file matches the folder with the same name in the same place that was there before the import; the second of that name matches the second. A new feed is stored with an empty title, and with the name of the file in `subscription.name`. New places use `ON CONFLICT (ifnull(folder_id, x''), feed_id) WHERE deleted_at IS NULL DO NOTHING`. `add_outlines` calls `search::renamed` for a feed that comes back, because it may have another name now.
- [x] **Step 8:** Run again. Expected: PASS. Commit `feat: keep feeds in folders, and list their articles`.

**As built:**
- `store/forest.rs` holds the tree in memory: it is read and repaired at once, changed there, and then stored in one transaction. Without a change nothing is written.
- A feed that moves to a folder where it already stands keeps its place there, and the other one is removed. Moving the ID of that one again brings it back, so that Undo works then too.
- Undo of a removed folder takes back what is still in the folder above, in whatever order it stands there now. When that folder was removed as well, it takes it from where that removal put it.
- When a feed in a removed folder was merged into another one before the Undo, the one that stays goes into the restored folder. If it stood above by itself before the merge, it keeps that place too. A merge is known by its trace: it ends the place and the subscription of the old feed at one moment.
- What stands in a folder that sync deleted keeps its position, now among those of the top level.
- The lists: a feed that is not followed, and an unknown folder, are `NotFound`.
- `done_all` uses a moment that no clock of Windows or macOS gives, because `undo_done_all` knows its articles only by that. It is never a whole microsecond: that is how Undo tells what was finished by hand.
- When stories come together, one that the user finished by hand keeps that time, also when `done_all` marked the other one earlier. So Undo does not open it again.
- The moment of a list is a number, not a time: triggers in memory give the newest number to each article that is new, joins or leaves a story, is led elsewhere by an edit, comes from another address of its feed, belongs to a feed that got a place in a folder or was restored after its removal, stands in a folder that was moved, or is in a story that a merge or the Undo of another "Mark all as done" opened again. A clock can stand still for 16 ms or go back. It holds until the store is closed. An article that the user opens again by itself counts as seen. **Known limit:** each open store counts only what it wrote itself. When a second copy of the app runs on the same data, what that one saves can be marked as done unseen. Undo brings it back.
- `done_all` leaves out what is too damaged for the list to show, and does not tell it in its number. `unread` still counts it, because looking at each card would take too long there.
- An export leaves nothing out because of its size, because other readers may take it. It can be larger than `opml::MAX_FILE`, which the app sees by the length of the text.
- An export has no name for a feed without one and without a title, instead of the host: importing it would make that its name for ever.

### Task 10: The desktop crate

**Needs Tasks 2 to 9 merged.**

**Files:** `crates/desktop/src/{backend,commands,lib,api,view,menu}.rs`, new `src/dialogs.rs`; `ui/src/api/{index,tauri,types}.ts`; tests `tests/{sources,opml,search,folders,articles}.rs`.

**Interfaces:** Consumes all of core. Produces the real commands. `dialogs.rs` has a trait, so that tests answer instead of a person:

```rust
pub trait Dialogs: Send + Sync {
    fn pick_opml(&self) -> Option<PathBuf>;
    fn save_opml(&self) -> Option<PathBuf>;
    fn confirm(&self, question: Question) -> bool;
}
pub enum Question { AllowAddress { host: String, port: u16 }, ExportPrivate { count: u32 } }
```

- [x] **Step 1:** Write failing tests: each new command maps errors to one code and never returns an address or a path; a refused or cancelled dialog changes nothing; `allow_private_feed` asks with the host and port that will be contacted, also for `http://[::1]:8080/`, and never asks for a public address: `Fetcher::private_host` tells, for the host of the link itself. When a public link leads to a private address, nothing is asked and the answer is `blocked_address`; `export_feeds(true)` asks before it writes, and the file is readable only by its owner; an import of 2,000 feeds in 300 folders answers at once and fetches in the background; every change to folders or intervals tells the UI, and one that is not allowed gives `not_allowed`; the starter feeds go to the top level; `export_feeds` tells how many private feeds it left out, and a file above `opml::MAX_FILE` is written whole, but the user hears that feedstone cannot read it again; `restore_folder` works once, and gives `not_found` for a folder that was not removed since the start; `done_all` and its undo tell the UI once; `open_discussion` opens only the address stored at that position; a search from the UI with 1 MB of text is cut; `find_podcasts` waits at least 3 seconds between two calls and has a time limit, and a private address that comes from a search is refused without offering the permission of `allow_private_feed`; the capability file has no permission of the dialog or file system plugin.
- [x] **Step 2:** Implement with `tauri-plugin-dialog`, called from Rust only, never on the main thread: `blocking_pick_file`, `blocking_save_file`, `blocking_show`. It brings the file system plugin with it, which stays unregistered. Texts of dialogs are under `dialogs` in the locale files, read as those of the menu are.
- [x] **Step 3:** After the start, call `catch_up(50)` on another thread until nothing is left, with a pause of 50 ms between calls, then tell the UI. Until then, `search` answers with `indexing`. Do the same after each refresh, and after a feed was added, renamed or moved to another address, because these leave work to it. One thread does all of it: what comes while it runs only makes it go on.
- [x] **Step 4:** Write failing tests for `missing` in `tests/articles.rs`, for what its table in `view.rs` needs from the rest:
  - An excerpt whose old full page is shown while the new one fails gives `update`, not `article`.
  - A page that loads without usable pictures gives `pictures` with `unusable`, also after the app was started again.
  - The filter in `open_article`: a load fails, then the feed gives the full text, and `pageError` and `missing` are `null`. When the feed gives an excerpt again, the failure is back without another request, until the user asks.
- [x] **Step 5:** Add `closed_folders: Vec<String>` to `Settings` in core, for the folders that are closed in the tree: read in `from_stored` like the others and bounded in `within_limits` (each ID once, at most 10,000, each up to 64 characters), with `#[serde(default)]` for a UI that does not send it. The UI sends it already, and Rust leaves it out. Test that it comes back after a restart, and that settings stored without it load. Then run `UPDATE_TYPES=1 cargo test -p feedstone-desktop`, remove the own `Settings` type in `ui/src/api/index.ts`, and add the field to the sample.
- [x] **Step 6:** Run `cargo test -p feedstone-desktop`. Expected: PASS. Commit `feat: connect sources, OPML and search to the app`.

**As built:**
- `Options.dialogs` is `None` for the dialogs of the system, and only then the plugin is registered. So a test can open none, even by mistake.
- One dialog at a time: a call that comes while one is open ends as if the user had cancelled it. After a refusal no question is asked for 5 seconds. Then the answer is `too_soon`, and the UI says that the app asks again in a moment.
- In both questions the safe answer is the default. Return, Escape, closing and every answer that is not known are a no, and only the button that says yes is a yes. The plugin cannot do that with two buttons: the first one gets Return, Escape works on macOS only for a button called "Cancel" in English, and closing gives the second one. So macOS has an alert of its own in `alert.rs`, the only file with `unsafe` code. Windows and Linux ask through the plugin with three buttons, a no first and last. On Linux the system marks no button as the default. Nobody has looked at the dialogs of Windows and Linux yet.
- `catch_up.rs` runs one task on the runtime, and each step where it may block. It looks for work once the window is open, after each look for feeds that are due, after every change of feeds or folders, and after a page was loaded. The UI hears once that the first look ended, because that may have joined stories, and later only of work that took several steps.
- `moving.rs` has the import, the export and the starter feeds. An export is written beside its file first and then takes its place, so a failure leaves the old one.
- A podcast search takes its turn in `Pace`, like the lookup of a pasted Apple link, so the two share the gap of 3 seconds and a pause that Apple asks for. It ends after 20 seconds, its wait included. The country is that of the system.
- `texts.rs` reads the language files for the menu and the dialogs.
- `save_settings` does not run on the main thread, because it may wait for a long write. The UI sends one at a time, which keeps their order.
- `FeedInfo` has `atHome`, for a feed on this computer or the home network, which exports leave out too, and `host`, which is `null` for a feed that is private or at home. The UI shows it for a feed that fails and has no site.
- Starter feeds get no name, so they show the host of their address until they were fetched.
- An excerpt that follows a full text has at least half of its length in the test of Step 4: core keeps the full text otherwise.

### Task 11: UI: search, lists and sources in the reader

**Files:** `ui/src/search/`, `ui/src/{home,commands,reader,keyboard,layouts}/`, `ui/src/api/sample*.ts`; tests beside them.

- [x] **Step 1:** Write failing tests against `sampleApi`, in both layouts: `/` and "Search" in the command menu open the Search screen with the focus in its field; results come 200 ms after typing stops, and an older answer never replaces a newer one; J, K, Enter, E and S work in the results, Escape goes from the article to the results and then to the field; empty, no results, failed and still indexing each have a text in three languages; the text and the place are kept when coming back.
- [x] **Step 2:** Write failing tests for the reader: with several sources it lists them, "Hacker News, 123 points" opens the discussion, and points use the plural and number format of the language; one source without a discussion adds nothing; an article that disappears from the list because it merged stays open, and E and S still work. And for what is missing, in three languages, where Task 10 has the tests in Rust: `update` says that this may be an older version, and never that the full article is missing; `pictures` with `unusable` says that the page has no pictures that fit this text; `page` says that this is the feed's text because the full page could not be used; `article` and the other reasons for `pictures` stay as they are.
- [x] **Step 3:** Write failing tests for the list of a folder or feed, in both layouts: it has the name as its title; J, K, Enter, E and S work, and what is done leaves it; Escape goes from the article to the list and then to Home, and in Home does nothing; a folder or feed that was removed meanwhile goes to Home; an empty one has a text in three languages, and one whose feed fails says so; another list never shows the articles of the one before. "Mark all as done" is a command there, without a key of its own; it says how many, Undo brings them back, and a failure says so.
- [x] **Step 4:** Implement. In `useArticles`, a `View` is `home`, `saved`, `search`, or a `ListId`, so that lists and keys are shared. Only the last search and the last list are kept. `Main` holds the list that is open, with the function `openList(list: ListId, name: string)`. The title follows a new name of the folder or feed. Task 13 gives it to the tree. `useUnread`, which Task 1 made to ask at the start and after each change, asks at most every 5 seconds, and lowers the counts itself, by the `feeds` of the card, when an article is read or done. "Mark all as done" on the open list waits while it loads for the first time. After a load that failed, it only loads the list again and says so: marking needs another press, once the user can see the list.
- [x] **Step 5:** Run `pnpm test`, `pnpm lint` and `pnpm typecheck`. Expected: PASS. Commit `feat: add search, and lists of folders and feeds`.

### Task 12: UI: feeds and settings

**Files:** `ui/src/{feeds,starter,settings}/`; tests beside them.

**Interfaces:** Produces for Task 13 `FeedMenu`, the menu of a feed, which takes `folderItems?: ReactNode`, `FeedDetails`, the second line of a feed with its address, interval and failure, `FirstRun`, `MoveFeeds`, the part with "Import" and "Export", and `CheckProgress`, which takes `unchecked: number` and `total: number`. `Main` counts the total with `useCheckTotal`, so that it sees every number, and passes it on as `checkTotal`. `FeedMenu` marks all as done through `onDoneAll(list: ListId)`, which is `markAllDone` of `useHomeCommands`: it serves any list, folders too. `Main` calls `useFeeds`, `useTree` (the folders), `useMoveFeeds` and `useStart` once for the whole window: screens get what these return, and import and "Start" go on when people leave the screen. Its `reload` loads the articles, feeds, folders and counts again, also without `articles-changed`. Home without feeds shows `StartScreen`: the field for an address, `FirstRun` and `MoveFeeds`.

- [x] **Step 1:** Write failing tests: without feeds, the first screen offers topics and reading languages, chosen from the language of the app, and still lets the user paste an address or import a file; each topic shows how many feeds it has in the chosen languages; "Start" with nothing chosen is not possible; afterwards Home shows that articles are on their way. `CheckProgress` shows "120 of 800 checked" until all were, and then nothing: the first number is what `unchecked` fell from its highest value since it was 0, and it is told to a screen reader only at the end.
- [x] **Step 2:** Write failing tests for adding: text that is no address searches podcasts and shows titles and authors, only after Enter; `blocked_address` offers "Allow this address", which calls `allowPrivateFeed`; the hint names what can be pasted.
- [x] **Step 3:** Write failing tests for the menu of a feed: "Rename", where an empty name goes back to `ownTitle` and says which that is, and the way back is offered only when the feed is `named`; "Mark all as done"; "Always load the full page", missing when `canLoadPages` is false; "Private feed", with one sentence on what it does; "Check for new articles", with "As in the app", "Automatic" and the fixed intervals; and for "Import" and "Export" with "Include private feeds": both reports use plurals, that of an export says how many private feeds were left out, and cancelling shows nothing.
- [x] **Step 4:** Write failing tests for intervals: each feed shows the one in use, such as "Every 30 minutes", with "automatic" when it is; a paused feed shows until when, in the format of the language; Settings has "How often to check" with "Automatic" chosen at first, one sentence on what it does, and a note that a feed can have its own.
- [x] **Step 5:** Implement, run the three checks of `ui/`. Expected: PASS. Commit `feat: add starter lists, podcasts, OPML and intervals`.

### Task 13: UI: the tree

**Needs Tasks 11 and 12 merged.**

**Files:** `ui/src/folders/{Tree,TreeRow,FolderMenu,MoveTo}.tsx`, `ui/src/folders/useTree.ts`, `ui/src/home/{Sidebar.tsx,Main.tsx,screens.ts}`, `ui/src/feeds/{FeedsScreen.tsx,useFeeds.ts}`, `ui/src/api/sample*.ts`; tests beside them.

**Interfaces:** Consumes `FeedMenu`, `FeedDetails`, `FirstRun`, `MoveFeeds`, `CheckProgress`, `openList`, `useUnread`, and `useFeeds` and `useTree` from `Main`. Produces `Tree`, which takes `onOpen(list: ListId, name: string)` and `details?: (feed: FeedInfo) => ReactNode`. The sidebar uses it without details, and the Feeds screen with them.

- [x] **Step 1:** Write failing tests for the places: in the sidebar, Home, Saved, Search, the tree, Feeds, Settings, and the menu of commands, in this order; with 500 feeds in a window 600 pixels high, the tree scrolls and all the others stay in view, "Restart" of an update too; the row of the open list is marked and scrolled into view; below 1000 pixels the sidebar has no tree and only icons, and the Feeds screen has it; without feeds there is no tree. After an import and after "Start", `CheckProgress` stands above the list of Home, also when that is empty, and on the Feeds screen, with `unchecked` from `useUnread`.
- [x] **Step 2:** Write failing tests for the tree: nested, in the order of the store; a feed in two folders is in both, and both rows are marked when it is open; a folder opens and closes with `aria-expanded`, all are open at first, and that is the same in both places until the app is closed; a folder without a name shows "Untitled"; the indent stops growing after the sixth level; counts of 0 are not shown, and one above 999 is "999+"; 1,000 feeds render without a delay that is felt.
- [x] **Step 3:** Write failing tests for the keyboard: the tree is one stop for Tab, and remembers its row; Up and Down move between rows, Right and Left open and close a folder, Enter opens the list of the row and not the selected article, Option with Up or Down moves the row among its neighbours, and the focus follows it. The tree handles these itself, because `pressedShortcut` ignores Option. J and K still work on the articles; E, S and O do nothing there (changed after the review). The menu of a row opens with the key for menus and with Shift and F10, and has "Move up" and "Move down".
- [x] **Step 4:** Write failing tests for changes: "New folder" and "Rename" ask for a name in a dialog, and an empty one cannot be stored for a folder; "Move to" lists the folders with their path and "Top level", can be searched, and leaves out what is not allowed; "Remove from this folder" is there only for a feed with more than one place; "Mark all as done" is in the menu of a folder; a change shows at once, and goes back with a message when it is not stored.
- [x] **Step 5:** Write failing tests for removing: a folder goes at once, what it held is one level up, and Undo brings it back; the message says that the feeds stay; removing a feed says so when it stands in several folders, and Undo brings it back to all; when the open list was removed, Home is shown.
- [x] **Step 6:** Implement with the dialog, menu and command parts in `components/ui`. Check in English, Spanish and Portuguese that no text is cut at 900 pixels, and compare with the mockup at 1440.
- [x] **Step 7:** Run the three checks of `ui/`. Expected: PASS. Commit `feat: show folders and feeds in the sidebar`.

### Task 14: The whole app

- [x] **Step 1:** Run 008 to 010 together, from a copy of a real version 7 database, and compare feeds, articles and states before and after. Two backups are left.
- [ ] **Step 2:** In a new data folder with the real network, follow one of each source from the table above, and read an article of each. Also paste the address of a YouTube feed, and check that it works as an ordinary feed and that a video opens the original page. (Done, except that arXiv's feed was empty that day and YouTube was not asked, because it is paused.)
- [x] **Step 3:** Run `examples/starters.rs`. Give the owner the list of starter feeds to approve.
- [ ] **Step 4:** Measure start, memory, the size of the database and the time of `catch_up`, and compare with `docs/research/phase-1b-first-use.md`. Do what that file left for an unlocked screen: scrolling, animations, messages that leave after Undo, the mark of a chosen setting, and the mockup at 1440 pixels. (Measured without a window, because the screen was locked: the real window is left for the owner.)
- [x] **Step 5:** Spend a first evening with it: import a real file with hundreds of feeds, watch the progress, read a folder, mark one as done and undo it.
- [x] **Step 6:** Fix what breaks normal use. Write the rest in `docs/research/phase-1c-first-use.md`.
- [ ] **Step 7:** Tick 1c in the roadmap, log the owner's answers in `docs/decisions.md`, add "Lead", "Discussion", "Folder", "Place", "Interval" and "Old article" to the glossary, update sections 6 to 8 of the design, and add the text that the owner approved to `docs/security.md`. Commit `docs: record phase 1c`. (Done, except two things that wait for the owner: the text of `docs/security.md`, and the answers for `docs/decisions.md`.)

## How it is tested without the network

- A source is a function from a link or an answer to data, so its tests build a `Response` by hand. Samples are handwritten in the shape of the real answers, with invented content.
- `Refresher` takes its sources as a value. Tests give it one that points to `wiremock` on this computer, with that port allowed.
- The store is tested on real SQLite files, including databases of versions 7 and 8 made by SQL in the test.
- Dialogs sit behind a trait, and the UI runs on `sampleApi`.
- Only `examples/read.rs`, `examples/starters.rs` and Task 14 use the network, by hand.

## What `docs/security.md` would need

Its text is the owner's to approve. This plan does not change it.

- **OPML files:** limits on size, depth, outlines and tags; no document types or external entities; only http and https; an import never allows a private address. A tree has at most 32 levels, and reading it ends whatever sync brings.
- **Answers of sources:** a source's request goes through the same fetcher and limits; an address found in an answer is as hostile as any link. A source may make one further request for a feed.
- **Limits for all feeds:** 2 GB a day together, then 250 KB for each feed, and 2 requests at a time for each host, images not counted, so that a file with thousands of addresses can neither fill the disk nor be aimed at one server.
- **Article hijacking:** the exact rule of Task 5: a text counts as the site's own only by the address that answered when it was saved, and is never kept beside the title of another. New accepted risk: when no source is on the article's own site, a hostile feed's title and excerpt can show until the page is loaded, with that feed's name beside them.
- **Private addresses:** allowed for one feed, one host and one port, after a native dialog, with a fetcher of its own. The permission is stored on the device and never synced. Images there stay blocked.
- **Private feeds:** how likely secrets are detected, that this can miss some, and that an export with them asks in a native dialog.
- **Links that a feed gives:** none takes a login, neither the user's nor one that the feed writes itself, so pages and pictures of a private feed are asked without it. A link that is only the feed's address, or the one that answered after a redirect, is not stored for the reader. A secret in the path of a feed's address cannot be told from the rest of the path, so a relative link can still have it. An entry that was stored before this keeps such a link until its feed next answers with it: not while the feed answers that nothing changed (304), and never once the entry has left the feed.
- **Search:** terms are quoted and passed as parameters; limits on length, terms and time.
- **The dialog plugin:** used by Rust only, no permission for the window, and the file system plugin that it depends on is not registered.
- **Two addresses of one feed:** joined only by a redirect on the same host, never from `https` to `http`.
- **Backups of the database:** the one just made and the highest other one stay, and only files with our exact name are deleted.
- **YouTube:** the player, its frame and its accepted risk are described there but paused.
- **Privacy:** Apple learns podcast searches; Google learns which items of Hacker News's front page were looked up, which are the same for everyone.

## Open items of 1a and 1b

| Item | Where |
|---|---|
| Original pages kept for 30 days (1b, Task 5, step 3b) | Not here: an item of its own in the roadmap. Nothing in 1c reads them |
| One function in core for a whole refresh | Task 4 |
| Memory of hostile list feeds | Task 4, choice 9 |
| Feeds on private addresses, with a native confirmation | Tasks 4, 10, 12 |
| Adaptive refresh | Task 4 |
| Articles from Cloudflare without pictures | Not here: done by `pguridi/feed-without-pictures`, migration 007 |
| arXiv IDs of each revision; a canonical link to the home page; words in Japanese and Chinese | Tasks 3, 5, 6 |
| Checks on an unlocked screen, and the mockup at 1440 pixels | Task 14 |
| Repeated titles and tags in link posts, related links in Xataka, `<br><br>` paragraphs, `base href` | Not here: "Better extraction" in the roadmap |
| Boxes for YouTube without a title; Vimeo and other players | Not here: later, with the YouTube player |
| One copy of the app at a time, a locked database at the start, 0.5 % of the processor when idle | Not here: 1d, with the menu bar. Until then two copies could ask arXiv at once |
| Focus ring of Undo, cut titles in three panes at 900 pixels | Not here: small, for any UI task that touches them |
| The rare cases of entries without a stable ID, at the end of the plan of 1a | Not here: still open, and merging does not make them worse |

## What the owner can try at the end

1. Start with an empty data folder, choose three topics and two languages, and have articles within a minute.
2. Paste a GitHub repository, a Bluesky profile and `news.ycombinator.com`. Search for a podcast by name.
3. Find a story that a blog and Hacker News both have: one card, both sources, the points, and a link to the discussion.
4. Import the OPML file of another reader, watch how many feeds are checked, and find its folders in the sidebar. Export it again, and compare.
5. Open a folder and a single feed, mark all as done, and undo it. Move a feed with the keyboard, rename it, and remove a folder.
6. Set the app to check every 3 hours and one feed to every 15 minutes, and see on each feed which one is in use.
7. Search for a word with and without its accent, and for something marked as done last week.
8. Turn on "Always load the full page" for a feed that shows too little, and read the whole article.
