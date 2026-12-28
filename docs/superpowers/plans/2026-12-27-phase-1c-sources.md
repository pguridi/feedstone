# Phase 1c: All Sources Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Each task may run in its own Orca workspace; "Order and ownership" says which can run side by side.

**Status:** the owner answered the questions that shape the schema; see "Decided". No work has started. Before Task 1, `pguridi/feed-without-pictures` must be in `develop`, because it brings migration 007.

**Goal:** Follow podcasts, Bluesky, Mastodon, GitHub, arXiv, Substack, Medium and Hacker News by pasting a link, start from bundled lists, see a story once even when several sources have it, keep feeds in folders, move them in and out with OPML, and search everything.

**Architecture:** Each source is one file behind version 2 of the source contract: it resolves a link to a feed address and reads the answers that core fetches. Merging groups articles under a lead article and never moves or deletes what a feed said. Search keeps a small trigram index of folded text and checks each match in Rust. A whole refresh becomes one type in core, so a server can use it too.

**Tech Stack:** As in 1a and 1b. New direct dependencies: `quick-xml` 0.42 (MIT, already in the lock file through `feed-rs`), `flate2` 1.2 (MIT or Apache-2.0, already in the lock file, pure Rust backend), `tauri-plugin-dialog` 2.9 (MIT or Apache-2.0, new).

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 5 to 9, 11, 12, 15 and 16, and `docs/security.md`.

**Not in 1c:** YouTube as a source and its player (paused, see the roadmap); audio, the menu bar icon, fetching while closed (1d); ranking by points, labels (phase 2); better extraction and the paywall signal (their own roadmap items). See "Open items of 1a and 1b".

## Decided

| Question | Answer |
|---|---|
| YouTube | Paused by the owner. It is in neither 1c nor 1d; see "Later" in the roadmap. A YouTube feed that somebody pastes works as an ordinary feed, and videos open the original page, as today |
| GitHub releases | Through `releases.atom`, which each releases page advertises but no GitHub document that we found describes, and which `robots.txt` closes to crawlers. **By the coordinator, owner to confirm.** The alternative is GitHub's documented REST API, also without a key, but limited per hour and address |
| Merging | Articles are grouped under a lead, and nothing is moved. Decided by the owner |
| Folders | Real and nested, so that OPML maps one to one, up to 32 levels. Decided by the owner. A feed is subscribed once and may stand in several folders, because exports of other readers have that. **That part by the coordinator, owner to confirm.** The schema fits both answers |
| How often feeds are checked | A setting of the app, "Automatic" by default, and an override for each feed. Decided by the owner. See "Intervals" |
| "Always load the full page" | A switch for each feed, for those that cut their text without a sign. Decided by the owner. Migration 007 already loads the page when a feed says that it left out pictures |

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
| 9 | Original pages are stored compressed in the database | Files, as for images, which need their own cleanup |
| 10 | Hostile list feeds: once a feed used its 80 MB, its other items are not converted (632 to 221 MB in the trial). They lose text and description | Parse in a helper process, which returns all memory but is a new moving part |
| 11 | Images on a private address stay blocked, also for an allowed feed | A second image cache with its own permission |
| 12 | arXiv papers are one article for all revisions, and replacements of papers we do not have are skipped | Each revision as news |
| 13 | Links to `substack.com/@name` are not recognised | Resolve them by reading undocumented pages |
| 14 | Eight starter topics; the owner approves the list of feeds in Task 14 | More topics with fewer checked feeds |
| 15 | The Feeds screen holds the tree, and the sidebar stays as it is | The tree in the sidebar: quicker to reach, but a narrow window has only icons there, and 200 feeds would push Settings away |
| 16 | Only a folder opens a list of articles | A single feed too, which is nearly free, because the query is the same |
| 17 | Things are moved with a menu and with Option and the arrow keys | Dragging as well, which needs a library and still a way without a mouse |
| 18 | The name of a feed in an OPML file is kept and shown. The app cannot change it | "Rename" in the menu of each feed; the column is there |
| 19 | Importing adds and never moves: a folder with the same name in the same place is used again, and what is there keeps its place | Put each import in a new folder, so that a second import doubles everything |
| 20 | Removing a folder that is not empty asks: keep what is in it, one level up, or also unsubscribe from the feeds that stand nowhere else | Always keep the feeds, and remove them one by one |
| 21 | The fixed intervals are 15 and 30 minutes, 1, 3, 12 and 24 hours | Any number of minutes, which needs a field and its errors |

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
- Limits of the design: 50 MB per feed in 24 hours; automatic checks between 15 minutes and 24 hours; arXiv one request per 3 seconds.
- Hacker News points are looked up only for items that came from Hacker News.
- User agent `feedstone/0.1`. No personal details in any request.
- `pnpm tauri dev` uses the data of the installed app. Never run a branch there whose migration is not in `develop` yet: it can still change. Give `Options::folder` another folder.
- Disk space is short. Run at most two Rust workspaces at a time, and remove `target/` of a workspace after its merge.
- After each task: `simplify`, the tests again, then review.

## Review Focus

1. A hostile feed links to a newspaper's article and gives a false text. The newspaper's own words are shown, or the page is loaded; the false text never replaces them. (Task 5)
2. An existing library of 20,000 articles meets merging and search for the first time: the app opens at once, and the work is done in the background, also after quitting halfway. (Tasks 5, 7, 10)
3. An OPML file from another reader with 2,000 feeds in nested folders, half of them dead: the import ends at once, reading stays smooth, each dead feed shows a quiet marker, and importing the file again doubles nothing. (Tasks 4, 8, 9)
4. The article on the screen merges into another one while it is read: the reader stays open, and done and saved act on the merged article. (Tasks 5, 11)
5. A link looks like a Mastodon profile on a site that is none, such as `youtube.com/@name`: it is treated as an ordinary link, as today. (Tasks 2, 4)

## Folders

**In the store.** `folder` has a parent, a name and a position. `folder_feed` holds the places of a feed: one row for each folder it stands in, and a null folder for the top level. Both are user data like `subscription`: UUIDv7, update time, device, deletions as markers.

- **Order.** Folders and feeds beside each other share one order, as in OPML. `position` is text that sorts byte by byte: the digits of a fraction, from `0-9A-Za-z`, never ending in `0`. There is always a position between two others, so a move changes one row, and two devices that sort at once do not overwrite each other. Equal positions are ordered by ID.
- **Reading never fails.** Sync may bring a parent that is deleted or missing, or two folders inside each other. A folder whose chain does not reach the top through at most 32 live folders is shown at the top level. A subscribed feed without a live place is shown at the end of the top level, in the order in which feeds were added. Each write first gives such feeds a real place.
- **Removing a feed** unsubscribes from it everywhere, and Undo brings back its places. Adding it later as a new one starts at the end of the top level.
- Two folders beside each other may have the same name, because OPML allows it.

**In the app.** The Feeds screen shows the tree in place of the list. A folder's name opens its articles, with those of the folders inside it: newest first and without what is done, like Everything else. It is one more list for the layout that is in use, so neither layout changes. In One list an article takes over the main area; in Three panes it opens beside the folder's list. The sidebar keeps "Feeds" marked, and Escape goes back to the tree, to the same folder.

**OPML.** Reading a file into an empty app and writing it again gives the same tree, order and names. This is not kept:

- Private feeds, unless the user includes them, as the design asks. Their folder stays, also when it is then empty.
- The head of the file, comments, and attributes other than `text`, `title`, `type`, `xmlUrl` and `htmlUrl`, such as categories and the settings of other readers. When `text` and `title` differ, `title` wins.
- Outlines that are neither a feed nor a folder, such as links. An outline without an address or anything inside it counts as an empty folder.
- Feeds inside the outline of another feed, which move behind it. A feed that comes twice in one folder is there once, and a feed with two names keeps the first.
- The exact spelling of an address and of the XML. A page that a source recognises, such as a Bluesky profile, becomes its feed. A feed without a name gets its own title.
- What is above a limit. The import says how many were left out.

A file never holds what only feedstone knows, such as importance or intervals.

## Intervals

For each feed, the first that applies:

1. **A pause that the server asked for**, also when the user asks to refresh. As today, it is cut at 24 hours, so that no server can silence a feed for good.
2. **The backoff after a failure:** 30 minutes, doubled with each failure up to 24 hours, as today, whatever interval is chosen.
3. The feed's own choice. It may also be "Automatic".
4. The app's choice, which is "Automatic" at first.

"Automatic" is a quarter of the usual gap between the feed's last posts, within 15 minutes and 24 hours, and 30 minutes when there are too few dates. It is measured on every successful fetch, also when a fixed interval is chosen, so that switching works at once. The gap between two requests to one source, such as arXiv, always holds as well.

A shorter choice counts from now, and a longer one from the next check. Refreshing by hand ignores intervals, as today.

## Order and ownership

```
007 (feed-without-pictures) ──> Task 1 ──> 2 to 8 ──> 9 ──> 10 ──> 11, 12 ──> 13 ──> 14
                                 008       5 (009), then 7 (010), then 6 (011)
```

This is the order in which work reaches `develop`. Tasks 11 to 13 can be built as soon as Task 1 is there, against the sample API, with 13 after 11 and 12, but they wait for Task 10: otherwise a dev build would show buttons that do nothing.

Tasks 2 to 8 need only Task 1, and can run side by side. Folders are a task of their own, in core (9) and in the UI (13), because each is as large as its neighbours. Task 9 needs 5, for articles in groups, and 8, for the test that imports and exports. It does not need 6 or 7. Suggested pairs of Rust tasks: 5 and 2, then 7 and 3, then 4 and 8, then 6. The tests of 6 and 7 about merged articles are written once 5 is merged. A file has one owner after Task 1. Whoever needs a change in another's file asks for it.

| Task | Owns | Migration |
|---|---|---|
| 1 Contracts | Everything it changes, until it is merged | **008** |
| 2 Link sources | `sources/{bluesky,mastodon,github,substack,medium}.rs`, `tests/link_sources.rs` | |
| 3 arXiv, Hacker News, podcasts | `sources/{arxiv,hacker_news,podcasts}.rs`, `tests/special_sources.rs` | |
| 4 Refresh and intervals | `pipeline/{refresh,subscribe,pace}.rs`, `store/{schedule,settings}.rs`, `sources/feed.rs`, `desktop/src/refresh.rs`, `tests/refresh.rs` | |
| 5 Merging | `store/{articles,merge,states,home,feeds}.rs`, `store/images.rs`, `tests/merge.rs` | **009** |
| 6 Pages | `pipeline/page.rs`, `store/pages.rs`, `extract/metadata.rs`, `tests/pages.rs` | **011** |
| 7 Search | `search.rs`, `store/search.rs`, `tests/search.rs` | **010** |
| 8 OPML and starter lists | `opml.rs`, `starter.rs`, `starter/lists.json`, `examples/starters.rs`, `tests/{opml,starter}.rs` | |
| 9 Folders | `store/{folders,position}.rs`, `tests/folders.rs` | |
| 10 Desktop | The rest of `crates/desktop` | |
| 11 UI: search, lists and reader | `ui/src/{search,reader,home,commands}/`, locale keys `search`, `reader`, `commands`, `home` | |
| 12 UI: feeds and settings | `ui/src/{feeds,starter,settings}/`, locale keys `feeds`, `starter`, `settings` | |
| 13 UI: folders | `ui/src/folders/`, locale key `folders`; from Tasks 11 and 12, once they are merged, `ui/src/home/Main.tsx` and `ui/src/feeds/{FeedsScreen.tsx,useFeeds.ts}` | |
| 14 The whole app | Anything, after all others | |

Paths without a crate are in `crates/core/src/` or `crates/core/tests/`.

**Migrations.** The database counts how many have run, so they must reach `develop` in the order of their numbers, each complete. Nobody adds an empty file for later, because it would be frozen empty. Tasks 1, 5, 7 and 6 each add their file, its line in `MIGRATIONS` and its fingerprint in `a_released_migration_never_changes`: these lines of `store/migrations.rs` are the only ones that they share. Before its change goes to `develop`, each task that has a migration runs it on a copy of a real database, never on the original. If another branch takes a number first, the ones that are not in `develop` yet move up.

**Other work on the same files.** Checked on 2026-12-27.

| Branch | Same files as 1c | What to do |
|---|---|---|
| `pguridi/feed-without-pictures`, 2 commits | `pipeline.rs`, `sources/{mod,feed,excerpt}.rs`, `extract/choose.rs`, `store/{articles,migrations}.rs`, `desktop/src/{backend,view,images}.rs`, section 7 of the design | It goes first. Tasks 1, 4, 5 and 6 build on its `lacks_pictures` and `with_pictures` |
| `pguridi/release-channels`, release channels and automatic updates. It had no changes yet, so this is what it will probably touch | `Cargo.lock`, `crates/desktop/{Cargo.toml,build.rs,capabilities/main.json,src/{lib,commands,api,menu}.rs}`, `ui/src/{api,settings}/`, the locale files, `deny.toml` | Tasks 1, 10 and 12 meet it, and 13 in the locale files. Whoever reaches `develop` second merges it and runs the tests again. Task 1 should be short-lived for this reason. The test that the window has no permission of a plugin must name the dialog and file system plugins, not all plugins |

1c does not touch `.github` or `tauri.conf.json`. One point for that branch: a database that a dev build has migrated cannot be opened by an older stable build, so the two channels need separate data folders, or a clear message.

## Contracts

Task 1 creates all of this, with working defaults, so that the others compile from the start. Until its table exists, `search` finds nothing, `tree` gives every feed at the top level, the functions that change folders answer `NotFound`, `raw_page` gives `None`, and `save_raw_page`, `clean_pages` and `catch_up` do nothing.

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
    fn resolve(&self, link: &Url) -> Option<Resolution>;
    fn read_answer(&self, link: &Url, answer: &Response) -> Result<Url, SourceError>; // default: NotAFeed
    /// Whether this source reads the feed at this address. Worked out from the address each time.
    fn reads(&self, feed: &Url) -> bool;
    fn plan(&self, feed: &Url) -> Request;
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError>;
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
```

`ParsedFeed` gains `no_pages: bool`: the pages of its articles must not be fetched. `ParsedItem` and `NewItem` gain `discussion: Option<Url>` and `points: Option<u32>`.

### Store

```rust
/// `name` is what the user or a file calls it, and stays when the feed has another title.
pub struct NewFeed { pub url: Url, pub name: Option<String>, pub site: Option<Url> }
pub enum Outline { Folder { name: String, children: Vec<Outline> }, Feed(NewFeed) }
/// `id` is that of the folder, or of the place of the feed: a feed has one for each.
pub enum Node { Folder { id: Uuid, name: String, children: Vec<Node> }, Feed { id: Uuid, feed_id: Uuid } }
pub enum FolderFeeds { Keep, Unsubscribe }
pub struct Added { pub added: u32, pub present: u32 }
pub struct FeedOptions { pub private: bool, pub full_page: bool, pub no_pages: bool,
    pub allowed_host: Option<(String, u16)>, pub interval: Option<Interval> }
pub struct ArticleSource { pub feed_id: Uuid, pub title: String, pub discussion: Option<Url>, pub points: Option<u32> }

impl Store {
    pub fn add_outlines(&self, outlines: &[Outline]) -> Result<Added, StoreError>;  // one transaction, nothing is fetched
    pub fn export(&self, include_private: bool) -> Result<Vec<Outline>, StoreError>;
    pub fn tree(&self) -> Result<Vec<Node>, StoreError>;
    pub fn create_folder(&self, parent: Option<Uuid>, name: &str) -> Result<Uuid, StoreError>;
    pub fn rename_folder(&self, id: Uuid, name: &str) -> Result<(), StoreError>;
    /// Moves a folder or a place. `before` is what it then stands before; `None` is the end.
    pub fn move_node(&self, id: Uuid, folder: Option<Uuid>, before: Option<Uuid>) -> Result<(), StoreError>;
    pub fn place_feed(&self, feed: Uuid, folder: Option<Uuid>) -> Result<(), StoreError>;  // one more place, at the end
    pub fn remove_place(&self, id: Uuid) -> Result<(), StoreError>;                 // never the last one of a feed
    pub fn remove_folder(&self, id: Uuid, feeds: FolderFeeds) -> Result<(), StoreError>;
    pub fn folder_articles(&self, id: Uuid, cursor: Option<Cursor>) -> Result<Page, StoreError>;
    pub fn set_feed_interval(&self, id: Uuid, interval: Option<Interval>) -> Result<(), StoreError>;  // `None`: as the app
    pub fn feed_options(&self, id: Uuid) -> Result<FeedOptions, StoreError>;
    pub fn set_feed_private(&self, id: Uuid, private: bool) -> Result<(), StoreError>;
    pub fn set_feed_full_page(&self, id: Uuid, full_page: bool) -> Result<(), StoreError>;
    pub fn allow_host(&self, id: Uuid, host: &str, port: u16) -> Result<(), StoreError>;
    pub fn catch_up(&self, limit: u32) -> Result<bool, StoreError>;                 // merge, then index; true while work is left
    pub fn search(&self, query: &Query, cursor: Option<Cursor>) -> Result<Page, StoreError>;
    pub fn save_page(&self, /* as today, then */ final_url: &Url) -> Result<(), StoreError>;
    pub fn save_raw_page(&self, article: Uuid, url: &Url, html: &str) -> Result<(), StoreError>;
    pub fn raw_page(&self, article: Uuid) -> Result<Option<(Url, String)>, StoreError>;
    pub fn clean_pages(&self, now: Timestamp) -> Result<(), StoreError>;
}
```

`Article` gains `sources: Vec<ArticleSource>`. `FeedInfo` gains `private`, `full_page`, `no_pages`, `interval: Option<Interval>`, `checked_every: Duration`, which is what is in use, and `paused_until`. Its title is the user's name for the feed, else the feed's title, else the host of its address. `Settings` gains `reading: Vec<ReadingLanguage>` (`En`, `Es`, `Pt`), empty by default, and `interval: Interval`. `StoreError` gains `NotAllowed`, for a folder moved into itself or below level 32, an empty name, and the last place of a feed.

```rust
/// In `settings.rs`. Stored as text, in the settings and for a feed. An unknown name counts as not chosen.
#[derive(Default)]
pub enum Interval { #[default] Automatic, M15, M30, H1, H3, H12, H24 }
/// `measured` is the automatic one, when there is one.
pub fn in_use(feed: Option<Interval>, app: Interval, measured: Option<Duration>) -> Duration;
```

`merge::lead(conn, article) -> Uuid` and `merge::shown(conn, lead) -> Uuid` give the article that stands for one in lists, and the one whose content is shown. Until Task 5 both give the same ID back. Two hooks are empty functions at first: `merge::place(tx, article)`, which `save_one` and `save_page` call last, and `search::index(tx, lead)`, which `update_lists` calls last.

### Pipeline

`pipeline.rs` is split without changing behaviour: `pipeline/mod.rs` (errors, shared helpers), `subscribe.rs`, `refresh.rs`, `page.rs`, `landing.rs`.

```rust
pub struct Refresher { /* store, sources, fetcher, when each feed was last fetched */ }
impl Refresher {
    pub fn new(store: Arc<Store>, fetcher: Arc<Fetcher>, sources: Arc<Sources>) -> Refresher;
    /// `day` gives the local day of the moment when the refresh begins. `news` is called at most
    /// every 3 seconds while articles arrive.
    pub async fn refresh(&self, which: Which, day: impl Fn(Timestamp) -> Date, news: impl Fn()) -> Result<(), StoreError>;
    pub async fn subscribe(&self, link: &Url, allowed: Option<(String, u16)>) -> Result<Uuid, PipelineError>;
}
pub enum Which { Due, All }
// `PipelineError` gains `PagesNotAllowed`, which the UI gets as `refused`.
pub fn needs_page(article: &Article, options: &FeedOptions) -> bool;   // moves from desktop
```

### Rust and the UI

```ts
search(query: string, cursor: string | null): Promise<Page>;
findPodcasts(text: string): Promise<Podcast[]>;           // { title, author, link }
starterTopics(): Promise<StarterTopic[]>;                 // { id, feeds: { title, language }[] }
addStarter(topics: string[], languages: ReadingLanguage[]): Promise<number>;
importFeeds(): Promise<ImportReport | null>;              // { added, present, skipped }; null when cancelled
exportFeeds(includePrivate: boolean): Promise<boolean>;   // false when cancelled
allowPrivateFeed(link: string): Promise<FeedInfo | null>; // asks in a native dialog; null when refused
setFeedPrivate(id: string, isPrivate: boolean): Promise<void>;
setFeedFullPage(id: string, fullPage: boolean): Promise<void>;
setFeedInterval(id: string, interval: Interval | null): Promise<void>;
folders(): Promise<TreeNode[]>;   // { type: "folder", id, name, children } | { type: "feed", id, feedId }
createFolder(parent: string | null, name: string): Promise<string>;
renameFolder(id: string, name: string): Promise<void>;
moveNode(id: string, folder: string | null, before: string | null): Promise<void>;
placeFeed(feedId: string, folder: string | null): Promise<void>;
removePlace(id: string): Promise<void>;
removeFolder(id: string, unsubscribe: boolean): Promise<void>;
folderArticles(id: string, cursor: string | null): Promise<Page>;
openDiscussion(articleId: string, source: number, url: string): Promise<void>; // only if sources[source] still has it
```

`ArticleView` gains `sources: { title, discussion: string | null, points: number | null }[]`. `FeedInfo` gains `private`, `fullPage`, `canLoadPages`, `interval`, `checkedEvery` in minutes, and `pausedUntil`. `ErrorCode` gains `"not_opml"` and `"not_allowed"`. The UI never sends or receives a path.

---

### Task 1: Contracts, schema and split

**Files:** Create `store/sql/008_sources.sql`, `store/{merge,search,pages,folders,position,schedule}.rs`, `search.rs`, `opml.rs`, `starter.rs`, the eight source files, `pipeline/{mod,subscribe,refresh,page,pace}.rs`; modify `sources/{mod,feed}.rs`, `store/{mod,feeds,articles,migrations}.rs`, `settings.rs`, both `Cargo.toml`, `Cargo.lock`, `crates/desktop/{build.rs,capabilities/main.json,src/{api,commands,lib,view}.rs}`, `ui/src/api/`, the three locale files. Test: `tests/contract.rs`.

**Interfaces:** Produces everything under "Contracts". A source file starts as a type whose `resolve` gives `None` and `reads` gives `false`. A new command answers `unknown`. The sample API gives plausible data for each new call, so Tasks 11 to 13 need no Rust.

Migration 008:

```sql
ALTER TABLE feed ADD COLUMN no_pages INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item ADD COLUMN discussion TEXT;
ALTER TABLE item ADD COLUMN points INTEGER;
-- Null until the user decides: then the address tells.
ALTER TABLE subscription ADD COLUMN private INTEGER;
ALTER TABLE subscription ADD COLUMN full_page INTEGER NOT NULL DEFAULT 0;
-- A host and port on a private network that the user confirmed for this feed.
ALTER TABLE subscription ADD COLUMN allowed_host TEXT;
-- What the user or an imported file calls the feed. Null for the feed's own title.
ALTER TABLE subscription ADD COLUMN name TEXT;
-- How often to check the feed. Null for the choice of the app, which is in `setting`.
ALTER TABLE subscription ADD COLUMN check_interval TEXT;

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
CREATE UNIQUE INDEX folder_feed_once ON folder_feed (ifnull(folder_id, x''), feed_id);
CREATE INDEX folder_feed_by_feed ON folder_feed (feed_id);

-- The feeds that are there stand at the top level, by name as the list showed them. The IDs are
-- those of the subscriptions, which are UUIDv7 and unused in this table.
INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
SELECT
    subscription.id, NULL, feed_id,
    printf('%08dV', row_number() OVER (ORDER BY title COLLATE NOCASE, feed.id)),
    updated_at, device_id
FROM subscription JOIN feed ON feed.id = feed_id;

-- Local only: never synced. The automatic interval, measured from the dates of the last posts.
ALTER TABLE fetch_state ADD COLUMN interval_s INTEGER;
```

- [ ] **Step 1:** Write failing tests: a version 7 database with feeds, articles, picks and states opens, and all of them read back the same; its feeds, also a removed one, each have one place at the top level, by name; the same feed twice in one folder or twice at the top level is refused by the index; `restore_feed` keeps a feed's places, name and options, and `add_feed` of a removed one clears them; the settings of a version 7 database give `Automatic`, and so does an unknown name; new points on an unchanged entry are stored and the answer is still `Unchanged`; `Sources::built_in().of(url)` gives `feed` for an unknown address; a feed with `<generator>Substack</generator>` has `no_pages`.
- [ ] **Step 2:** Write failing tests for `looks_private`. True: `https://u:p@a.example/feed`, `?token=x`, `?auth=x`, `?key=x`, `/feed/private/x`, and a path segment of 20 or more characters that mixes letters and digits without a hyphen. False: `https://blog.example/feed.xml`, `/2026/12/a-long-title-with-many-words`, and `https://www.youtube.com/feeds/videos.xml?channel_id=…`, which stays an ordinary feed.
- [ ] **Step 3:** Run `cargo test -p feedstone-core --test contract`. Expected: FAIL to compile.
- [ ] **Step 4:** Implement. Points and the discussion stay out of the fingerprint. For the feed's comments link, `feed-rs` gives `LinkTarget::Comments`. An item without one has no discussion.
- [ ] **Step 5:** Split `pipeline.rs` in a commit of its own that only moves code.
- [ ] **Step 6:** Run every test of both crates and of `ui/`, clippy, `cargo deny check` and `scripts/check-rules.sh`. Expected: PASS, and the tests of 1a and 1b unchanged except for new fields.
- [ ] **Step 7:** Commit `feat: add version 2 of the source contract`.

### Task 2: Sources made from a link

**Files:** `sources/{bluesky,mastodon,github,substack,medium}.rs`; test `tests/link_sources.rs`, with small handwritten answers in the shape of the real ones.

**Interfaces:** Consumes `Source`, `FeedSource::parse`. Produces the types `Bluesky`, `Mastodon`, `GitHub`, `Substack`, `Medium`.

- [ ] **Step 1:** Write failing tests for `resolve`:

| Link | Result |
|---|---|
| `bsky.app/profile/bsky.app`, also with `/post/x`, or a `did:plc:…` | `Feed(…/profile/<name>/rss)` |
| `any.example/@name` | `Feed(https://any.example/@name.rss)` |
| `any.example/@name@other.example` | `Feed(https://other.example/@name.rss)` |
| `github.com/rust-lang/rust`, also `/releases/tag/1` or `/issues` | `Feed(…/rust-lang/rust/releases.atom)` |
| `github.com/rust-lang`, `/topics/rust`, `/settings/x` | `None` |
| `name.substack.com`, also with `/p/post` | `Feed(https://name.substack.com/feed)` |
| `substack.com/@name` | `None`, and not taken for Mastodon |
| `youtube.com/@name`, also with `www.` or `m.` | `None`, and not taken for Mastodon: it stays an ordinary link |
| `github.com.evil.example/a/b`, `evilsubstack.com` | `None` |
| `medium.com/@ev`, `/tag/rust`, `/some-publication/post-1a2b` | `Feed` at `/feed/@ev`, `/feed/tag/rust`, `/feed/some-publication` |
| `ev.medium.com` | `Feed(https://ev.medium.com/feed)` |

- [ ] **Step 2:** Write failing tests for the answers: Substack and Medium set `no_pages`; a cut Substack post is an excerpt; a GitHub release named `1.101.0` gets the title `rust 1.101.0`, and one that already names the project stays; Bluesky's date `18 Dec 2026 18:27 +0000` is exact; script in any title or description comes out as text.
- [ ] **Step 3:** Run `cargo test -p feedstone-core --test link_sources`. Expected: FAIL.
- [ ] **Step 4:** Implement. Hosts are compared whole, never by their end, except for `.substack.com` and `.medium.com` with the dot.
- [ ] **Step 5:** Run again. Expected: PASS. Commit `feat: follow profiles, publications and releases by link`.

### Task 3: arXiv, Hacker News and podcasts

**Files:** `sources/{arxiv,hacker_news,podcasts}.rs`; test `tests/special_sources.rs`.

**Interfaces:** Produces the types `Arxiv`, `HackerNews`, `ApplePodcasts`, and for Task 10:

```rust
pub struct FoundPodcast { pub title: String, pub author: String, pub feed: Url }
pub fn search_request(text: &str, country: &str) -> Option<Request>;   // None for empty text
pub fn read_results(answer: &Response) -> Result<Vec<FoundPodcast>, SourceError>;
```

- [ ] **Step 1: arXiv.** Write failing tests: `arxiv.org/list/cs.CL/recent` and `/list/cs.CL/new` resolve to `https://rss.arxiv.org/rss/cs.CL`; `arxiv.org/abs/2203.01250` gives `None`; `oai:arXiv.org:2203.01250v1` and `…v3` give the key `arxiv:2203.01250`; an entry whose description says `Announce Type: replace` or `replace-cross` is left out; `new` and `cross` stay, without that first line in their text; a feed without entries, as at weekends, is a feed; `gap()` is 3 seconds.
- [ ] **Step 2: Hacker News.** Write failing tests: `news.ycombinator.com/`, `/news` and `/rss` resolve to `https://news.ycombinator.com/rss`; `/item?id=1` gives `None`; the key is the number in the comments link, and that link is the `discussion`; the text "Comments" is dropped, so the item is an empty excerpt; `more` asks `https://hacker-news.firebaseio.com/v0/item/<n>.json` for at most 30 items, 100 KB each; the answers are matched by their `id`, in any order; an answer that is `null`, has `"score": "x"`, −5 or 10^12, or an ID that was not asked for, changes nothing; a comments link on another host gives no request.
- [ ] **Step 3: podcasts.** Write failing tests: `podcasts.apple.com/us/podcast/x/id527522523` resolves to `Ask(https://itunes.apple.com/lookup?id=527522523&entity=podcast)`; a result without `feedUrl`, or with one that is not http or https, is left out; no results give `NotAFeed`; a search keeps 100 characters of text, asks for `media=podcast&entity=podcast&limit=25`, takes a country of two letters or else `US`, and reads at most 1 MB; `&limit=200` inside the text is escaped; titles are plain text of at most 500 characters; artwork addresses are never read.
- [ ] **Step 4:** Run `cargo test -p feedstone-core --test special_sources`. Expected: FAIL. Implement, run again. Expected: PASS.
- [ ] **Step 5:** Commit `feat: add arXiv, Hacker News and podcast search`.

### Task 4: One function for a whole refresh

**Files:** `pipeline/{refresh,subscribe,pace}.rs`, `sources/feed.rs`, `crates/desktop/src/refresh.rs`; test `tests/refresh.rs`.

**Interfaces:** Consumes `Sources`, `FeedOptions`. Produces `Refresher`. The desktop crate keeps only the timer, the local day and the event.

- [ ] **Step 1:** Move the tests of `desktop/src/refresh.rs` that need no window to core, against `Refresher`: at most 6 at once; a panic stops no other feed; offline detection with 3 probes; a server's pause holds on request; two refreshes never run at once; the day on which it began is closed.
- [ ] **Step 2:** Write failing tests, with a source of the test that points to `wiremock`:
  - A source with a gap of 300 ms and three feeds: its requests are at least 300 ms apart and never overlap, while other feeds go on. Subscribing waits its turn too.
  - The answers to `more` are used; when they fail, the items are saved without them.
  - A link resolved by a source other than `FeedSource` that gives 404 or no feed is tried again as an ordinary link. An address of a YouTube feed is read by `FeedSource`.
  - A feed with `allowed_host` reaches that host and port. Another feed that redirects there gets `BlockedAddress`. The permission covers no second private host.
  - "Automatic": posts 2 hours apart give 30 minutes; 10 minutes apart 15 minutes; a week apart 24 hours; fewer than 3 dates 30 minutes; dates in the future do not count; a 304 keeps the last interval.
  - The order: a feed on `H1` in an app on `H24` is checked after 1 hour; a feed on `Automatic` in an app on `H24` by its posts; without a choice of its own, after 24 hours. With `M15`, `Retry-After: 7200` gives 2 hours, also when the user refreshes, and a 500 gives 30 minutes, then 1 hour. `checked_every` stays 15 minutes meanwhile, and `paused_until` tells of the pause.
  - Changing the choice of the app from `H24` to `M15` makes a feed due within 15 minutes, but not one that is paused or failing, nor one with its own choice. From `M15` to `H24`, `next_at` stays.
  - A feed whose stored title is empty, as after an import, takes its title and site from its first answer, and its name stays. Later answers change neither, as today.
  - 2,000 due feeds that answer 500 are all asked once, and the store stays usable meanwhile.
- [ ] **Step 3:** Write a failing test for memory: in a feed of 30 items, each `<li>a` repeated to 330 KB, the items after the 80 MB are used have no blocks, still have their title, link and date, and keep their keys when it is read again.
- [ ] **Step 4:** Implement. `save_settings` and `set_feed_interval` set `next_at` to the earlier of what it is and now plus the interval in use, only for feeds without failures or a pause. The gap is held per source ID in `pace.rs`. An allowed host gets a `Fetcher` of its own, made for that one feed. In `Channel::item`, convert nothing when `*room` is under 1,000 bytes.
- [ ] **Step 5:** Measure the peak memory of that feed in a release build, as in the memory report, and write it in the commit. Expected: about 220 MB instead of 632.
- [ ] **Step 6:** Run every test of core and of the desktop crate. Expected: PASS. Commit `feat: refresh all feeds from core`.

### Task 5: Merging

**Files:** `store/{merge,articles,states,home,feeds,images}.rs`, `store/sql/009_merge.sql`; test `tests/merge.rs`.

**Interfaces:** Produces `merge::place`, `merge::lead`, `merge::shown` and `merge::backlog(conn, limit) -> bool`. Every method of `Store` that takes an article's ID accepts that of any member and acts on its lead.

**How it works.** Each feed keeps its own article, exactly as in 1a, so `save_one` still never matches another feed. Articles that lead to the same page form a group. The oldest is the lead, by `first_seen` and then ID. Its row holds what lists show, and the user's states belong to it.

```sql
-- Where the article leads, as compared between feeds. Null until it was worked out, '' for none.
ALTER TABLE article ADD COLUMN page_key TEXT;
-- The article that stands for this one in lists. Null for one that stands for itself.
ALTER TABLE article ADD COLUMN lead_id BLOB REFERENCES article (id);
-- Of a lead: the member whose content is shown. Null for its own.
ALTER TABLE article ADD COLUMN shown_id BLOB REFERENCES article (id);
CREATE INDEX article_by_page ON article (page_key);
CREATE INDEX article_by_lead ON article (lead_id);
-- Then `article_card` is dropped and made again: only leads, `on_home` and `important` from any
-- member, and the site's name from the member that is shown.
```

**The key.** The item's link, or, once its page was loaded, `final_url`. The page's canonical link replaces it only on the same site as `final_url`. The key ignores the scheme, `www.`, a last slash, the fragment, tracking parameters, and `source=rss-…` on Medium. The first page of a site has no key, and a canonical link to it is ignored. This is a new function: `normalize_link` stays as it is, because stored links were made with it.

**Joining.** `place` works out the key and joins the group with that key, unless a feed has two or more articles with the key, or a member of the group comes from the same feed. An edit of an entry never leaves a group. Two groups that turn out to be one join under the older lead.

**Content.** Each member's own content is chosen between its feed and its page as today, including `with_pictures`. Among the members, the first that exists: a member whose feed's address (also `moved_to`) is on the site of the key, with full text or a loaded page; any member with a loaded page, showing the page alone; such an own-site member with an excerpt; the lead, marked as an excerpt whatever its feed says. The site that a feed claims for itself never counts.

- [ ] **Step 1:** Write failing tests for grouping:

| Case | Result |
|---|---|
| A blog's feed and Hacker News, same link but for `utm_source`, `www.` and a last slash | One card, both sources listed |
| Ten episodes of one podcast with one link, and Hacker News with the same link | The episodes stay apart |
| Two feeds that link to `https://a.example/` | Two cards |
| A shortened link whose page ends at the other's address | One card after the page is loaded |
| A page on `evil.example` whose canonical link is on `news.example` | Not merged |
| `?id=1` and `?id=2` | Two cards |
| The same entry in two arXiv categories | One card |

- [ ] **Step 2:** Write failing tests for content: with the newspaper's feed and a hostile feed with a longer, false text, title, text, image, authors and tags are the newspaper's, whichever arrived first; with only the hostile feed and Hacker News, the article is an excerpt, and after the page is loaded nothing of the hostile text is left; a hostile feed that names `news.example` as its site gains nothing; removing the newspaper's feed keeps its text.
- [ ] **Step 3:** Write failing tests for states: read in one, saved in the other, done in a third give all three; the older time is kept; a pick of the day follows to the lead, once; images of a saved article stay after cleaning; a call with the ID of a member changes the lead; reading it lowers the unread count of both feeds; an article from an important feed and another is important; `KnownItem::kinship` sees that a member is saved when its lead is.
- [ ] **Step 4:** Write failing tests for old data: a version 8 database with 1,000 articles, 100 of them twice, is merged by repeated `catch_up(200)`; stopping after any call and opening again continues; running it twice changes nothing.
- [ ] **Step 5:** Run `cargo test -p feedstone-core --test merge`. Expected: FAIL. Implement. `update_lists` writes a lead's row from the member that is shown, with the newest `sort_date` of all members.
- [ ] **Step 6:** Run `cargo test -p feedstone-core`, and the release test of Home with 20,000 articles, now with 2,000 merged. Expected: PASS within 200 ms.
- [ ] **Step 7:** Commit `feat: show a story once, with all its sources`.

### Task 6: Original pages and full pages

**Files:** `pipeline/page.rs`, `store/pages.rs`, `store/sql/011_pages.sql`, `extract/metadata.rs`; test `tests/pages.rs`.

```sql
-- Local only: never synced. The page as it arrived, compressed with gzip.
CREATE TABLE raw_page (
    article_id BLOB PRIMARY KEY REFERENCES article (id) ON DELETE CASCADE,
    url        TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    html       BLOB NOT NULL
) STRICT;
```

- [ ] **Step 1:** Write failing tests: after `load_full`, `raw_page` gives the same text and address; a failed extraction or a refused redirect keeps none; loading again replaces it; `clean_pages(now)` removes those older than 30 days, except of saved articles, also when the saved state belongs to the lead; a stored page that expands beyond 15 MB, or is damaged, gives `None` without filling memory; 5 MB of random text is stored and read.
- [ ] **Step 2:** Write failing tests for `needs_page` and `load_full`: never for a feed with `no_pages`, nor for a link on `substack.com`, `*.substack.com`, `medium.com` or `*.medium.com` from any other feed, which answers `PagesNotAllowed`; as today when the feed gave an excerpt or left out pictures; always for a feed with `full_page`, where the page is then shown even when the feed's text is longer, but not when extraction failed.
- [ ] **Step 3:** Write a failing test for `count_words`: Japanese and Chinese count one word for every two characters, so that a feed with 400 characters is not an excerpt for being short. English, Spanish and Portuguese give the same number as before.
- [ ] **Step 4:** Implement, and compress in `spawn_blocking`. Reading uses `GzDecoder` with `take`.
- [ ] **Step 5:** Run `cargo test -p feedstone-core`. Expected: PASS. Commit `feat: keep original pages for 30 days`.

A Substack or Medium publication on its own domain can only be recognised from its own feed. Reached through Hacker News, its page is loaded like any other when the user opens it.

### Task 7: Search

**Files:** `search.rs`, `store/search.rs`, `store/sql/010_search.sql`; test `tests/search.rs`.

**Interfaces:** Produces `Query::parse(text: &str) -> Option<Query>` (`None` when nothing is left to search), `search::fold(&str) -> String`, `Store::search`, `search::index(tx, lead)`, and `search::backlog(conn, limit) -> bool`.

```sql
CREATE TABLE search_row (
    id         INTEGER PRIMARY KEY,
    article_id BLOB NOT NULL UNIQUE REFERENCES article (id) ON DELETE CASCADE
) STRICT;
-- Holds no text, only which trigrams a row has.
CREATE VIRTUAL TABLE search_index USING fts5 (
    text, content = '', contentless_delete = 1, detail = none, tokenize = 'trigram'
);
```

**How it works.** `fold` makes lower case and removes accents, as the keys of tags do, and composes what is left. The index gets the folded title, authors, tags and text of the lead as it is shown, and the names of its sources. A query is split at spaces; words in quotes stay together; all must match. Each term of three or more characters becomes its trigrams, joined with `AND`, each as a quoted FTS5 string. SQLite gives the candidates newest first, and Rust checks each against its folded text until a page of 100 is full. A shorter term adds no condition to SQL. In scripts that separate words it must be a whole word. The check stops after 2 seconds and gives what it has.

- [ ] **Step 1:** Write failing tests: `acao` finds `Ação`; `SÃO` finds `são`; `日本語` and `日本` find `日本語の記事`; `AI` finds "An AI model" and not "he said"; `C#` finds `C#`; two words in any order; `"exact words"` only together; a term across two fields does not match; publisher tags and authors are found, site-wide tags are not; a done article is found; one of a removed feed only when saved; a merged article once, also by the name of its second source; an edited article by its new text and not its old; paging gives each once while new ones arrive.
- [ ] **Step 2:** Write failing tests with hostile input: `"`, `""`, `a" OR "b`, `text:x`, `NEAR(a b)`, `*`, `-x`, `'; DROP TABLE item; --`, a zero byte, 1 MB of text and 10,000 terms never give an error, and are searched as plain text. The query is cut to 200 characters and 10 terms. An article of 5 MB of one letter is indexed within a second in a release build.
- [ ] **Step 3:** Write a failing test for old data: a library without index is indexed by `backlog` in steps, and articles that are not indexed yet are only missing from results.
- [ ] **Step 4:** Run `cargo test -p feedstone-core --test search`. Expected: FAIL. Implement. Use no triggers: the store has `TRUSTED_SCHEMA` off.
- [ ] **Step 5:** Add a release test with 20,000 articles of 5 KB: a common word, a rare one and one without results each within 200 ms, a term of two letters within 2 seconds. Record the size of the index. Expected: about half of the text. Measured for this plan with SQLite 3.55 on 20 MB of English: 0.46 times the text, 0.22 ms for each article.
- [ ] **Step 6:** Commit `feat: search all articles`.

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

Limits of a file: 5 MB, 32 levels, 10,000 outlines, 2,000 feeds, 20 KB for one tag, 2,048 bytes for an address, 500 characters for a name, which is cut. More than 5 MB is `TooLarge`. What exceeds another limit is counted as skipped.

- [ ] **Step 1:** Write failing tests for reading: exports in the shape of other readers, with `title` or only `text`, `xmlUrl` in any case, and folders in folders, mixed with feeds, in the order of the file; an empty folder, one without a name, and two with the same name; a feed in two folders is in both; each item of the list "This is not kept"; Windows-1252 and UTF-16; a Bluesky profile as `xmlUrl` becomes its feed, because that needs no request, and a YouTube feed is added as it is.
- [ ] **Step 2:** Write failing tests with hostile files: ten levels of entities that would expand to gigabytes, and an external entity `file:///etc/passwd`, give no text from either; 100,000 nested outlines, one tag with 100,000 attributes, and a file cut in the middle end within a second, with the feeds that came before; `javascript:`, `file:`, `feed:` and `data:` addresses are skipped; `http://192.168.1.1/feed` is added but its refresh is refused like that of any feed; a title `<img src=x onerror=alert(1)>` stays text; HTML and JSON are `NotOpml`.
- [ ] **Step 3:** Write failing tests for writing: what was written is read back equal, for a tree of 32 levels, and with `"`, `&`, `<`, a line break and Arabic in the names of feeds and folders; writing twice gives the same bytes; no error or log contains an address.
- [ ] **Step 4:** Implement with `quick-xml` events. Skip `Event::DocType`, and resolve only the five entities of XML and numeric ones. Keep a stack of open folders instead of calling a function in itself. Check the length of a tag before reading its attributes, because `quick-xml` compares each with all before it.
- [ ] **Step 5: starter lists.** Topics: `programming`, `web`, `ai`, `security`, `linux`, `tech_news`, `science`, `space`. Each has 2 to 6 feeds, and at least one in each language, or else the UI says that it has none in that language. Only feeds that publishers offer for reading, with a post in the last 60 days, over https. These answered with a feed on 2026-12-27, and are the start: `blog.rust-lang.org/feed.xml`, `simonwillison.net/atom/everything/`, `blog.cloudflare.com/rss/`, `jvns.ca/atom.xml`, `krebsonsecurity.com/feed/`, `www.theverge.com/rss/index.xml`, `feeds.arstechnica.com/arstechnica/index`, `www.nasa.gov/feed/`, `www.quantamagazine.org/feed/`, `openai.com/news/rss.xml`, `huggingface.co/blog/feed.xml`, `web.dev/feed.xml`, `www.smashingmagazine.com/feed/`, `www.xataka.com/feedburner.xml`, `www.genbeta.com/feedburner.xml`, `hipertextual.com/feed`, `www.muylinux.com/feed/`, `www.microsiervos.com/index.xml`, `diolinux.com.br/feed`, `tecnoblog.net/feed/`, `manualdousuario.net/feed/`.
- [ ] **Step 6:** Write tests for the bundled file: it parses, topics are known, addresses are https and unique, none looks private. Write `examples/starters.rs`, which fetches each and prints its newest date and number of items. It is run by hand, never in CI.
- [ ] **Step 7:** Run `cargo test -p feedstone-core --test opml --test starter`. Expected: PASS. Commit `feat: import and export feeds, and add starter lists`.

### Task 9: Folders

**Needs Tasks 5 and 8 merged.**

**Files:** `store/{folders,position}.rs`; test `tests/folders.rs`.

**Interfaces:** Consumes `opml::{read, write}` in tests, and `merge::lead`. Produces the functions for folders, `add_outlines` and `export` of "Contracts", and:

```rust
/// A position between two others. `None` is the start or the end.
pub(super) fn between(after: Option<&str>, before: Option<&str>) -> String;
/// `count` positions in order after `last`, all of nearly the same length, for an import.
pub(super) fn run_after(last: Option<&str>, count: usize) -> Vec<String>;
```

- [ ] **Step 1: positions.** Write failing tests: `between` sorts strictly between its two, for 1,000 random pairs and for the positions that migration 008 wrote; it never ends in `0`; 1,000 times at the end, or into the same gap, stays under 200 bytes; `run_after` with 10,000 is in order, each at most 8 bytes longer than `last`.
- [ ] **Step 2: OPML.** Write failing tests that import into an empty store and export again: the same outlines for a file with 5 levels, feeds and folders mixed, two folders with the same name, and a feed in three places; also after a first refresh gave the feeds other titles. Importing the same file twice changes nothing, and the second time every feed is `present`. A second file with the same folder adds to it at the end, and moves and renames nothing. A removed feed comes back, only at the places of the file. No imported feed keeps a `next_at`. Without `include_private`, feeds that are marked or only look private are missing, and their folder is there.
- [ ] **Step 3: changes.** Write failing tests: moving to the start, the end and between two; a move changes one row; a folder into itself, into one inside it, or below level 32, also with what it contains, is `NotAllowed` and changes nothing; an empty name is `NotAllowed`, and one is cut at 500 characters; a feed that moves to a folder where it already stands is there once; its last place cannot be removed; a place of a removed feed shows nowhere, and `restore_feed` brings it back.
- [ ] **Step 4: removing.** Write failing tests: `Keep` puts what was inside one level up, where the folder stood and in the same order; `Unsubscribe` removes the feeds of the folder and of those inside it, but not one that also stands elsewhere; saved articles stay; an error halfway changes nothing.
- [ ] **Step 5: damaged data.** Write failing tests with rows written by SQL, as sync may bring them: two folders inside each other, a deleted parent, 40 levels, equal positions, a position that is empty or `~`, and a feed without a place. `tree` ends, shows every live folder once and every subscribed feed at least once, and all of them can be moved.
- [ ] **Step 6: articles.** Write failing tests: a folder gives the articles of its feeds and of the folders inside it, once each, newest first, without what is done and with what is in Priority; an article in a group is there when any member's feed is in the folder; paging gives each once while new ones arrive. In a release build with 20,000 articles and 500 feeds, a folder with one quiet feed answers within 200 ms, as does one with all feeds.
- [ ] **Step 7:** Run `cargo test -p feedstone-core --test folders`. Expected: FAIL. Implement. A folder of the file matches the folder with the same name in the same place that was there before the import; the second of that name matches the second. A new feed is stored with an empty title, and with the name of the file in `subscription.name`. New rows use `ON CONFLICT (ifnull(folder_id, x''), feed_id)`, so that a deleted place comes back instead of failing.
- [ ] **Step 8:** Run again. Expected: PASS. Commit `feat: keep feeds in folders`.

### Task 10: The desktop crate

**Needs Tasks 2 to 9 merged.**

**Files:** `crates/desktop/src/{backend,commands,lib,api,view,menu}.rs`, new `src/dialogs.rs`; tests `tests/{sources,opml,search,folders}.rs`.

**Interfaces:** Consumes all of core. Produces the real commands. `dialogs.rs` has a trait, so that tests answer instead of a person:

```rust
pub trait Dialogs: Send + Sync {
    fn pick_opml(&self) -> Option<PathBuf>;
    fn save_opml(&self) -> Option<PathBuf>;
    fn confirm(&self, question: Question) -> bool;
}
pub enum Question { AllowAddress { host: String, port: u16 }, ExportPrivate { count: u32 } }
```

- [ ] **Step 1:** Write failing tests: each new command maps errors to one code and never returns an address or a path; a refused or cancelled dialog changes nothing; `allow_private_feed` asks with the host and port that will be contacted, also for `http://[::1]:8080/`, and never asks for a public address; `export_feeds(true)` asks before it writes, and the file is readable only by its owner; an import of 2,000 feeds in 300 folders answers within 2 seconds and fetches in the background; every change to folders or intervals tells the UI, and one that is not allowed gives `not_allowed`; the starter feeds go to the top level; `open_discussion` opens only the address stored at that position; a search from the UI with 1 MB of text is cut; `find_podcasts` waits at least 3 seconds between two calls and has a time limit; the capability file has no permission of the dialog or file system plugin.
- [ ] **Step 2:** Implement with `tauri-plugin-dialog`, called from Rust only, never on the main thread: `blocking_pick_file`, `blocking_save_file`, `blocking_show`. It brings the file system plugin with it, which stays unregistered. Texts of dialogs are under `dialogs` in the locale files, read as those of the menu are.
- [ ] **Step 3:** After the start, call `catch_up(200)` on another thread until nothing is left, with a pause of 50 ms between calls, then tell the UI. The daily cleaning also calls `clean_pages`.
- [ ] **Step 4:** Run `cargo test -p feedstone-desktop`. Expected: PASS. Commit `feat: connect sources, OPML and search to the app`.

### Task 11: UI: search, folder lists and sources in the reader

**Files:** `ui/src/search/`, `ui/src/{home,commands,reader}/`; tests beside them.

- [ ] **Step 1:** Write failing tests against `sampleApi`, in both layouts: `/` and "Search" in the command menu open the Search screen with the focus in its field; results come 200 ms after typing stops, and an older answer never replaces a newer one; J, K, Enter, E and S work in the results, Escape goes from the article to the results and then to the field; empty, no results, failed and still indexing each have a text in three languages; the text and the place are kept when coming back.
- [ ] **Step 2:** Write failing tests for the reader: with several sources it lists them, "Hacker News, 123 points" opens the discussion, and points use the plural and number format of the language; one source without a discussion adds nothing; an article that disappears from the list because it merged stays open, and E and S still work.
- [ ] **Step 3:** Write failing tests for the list of a folder, in both layouts: it has the folder's name as its title; J, K, Enter, E and S work, and what is done leaves it; Escape goes from the article to the list and then to the Feeds screen; the sidebar marks "Feeds"; a folder that was removed meanwhile goes back to the Feeds screen; an empty one has a text in three languages; another folder never shows the articles of the one before.
- [ ] **Step 4:** Implement. In `useArticles`, a `View` is `home`, `saved`, `search` or a folder, so that lists and keys are shared. Only the last search and the last folder are kept. `Main` holds the folder that is open, with the function `openFolder(id: string, name: string)`. Task 13 passes it to `FeedsScreen`.
- [ ] **Step 5:** Run `pnpm test`, `pnpm lint` and `pnpm typecheck`. Expected: PASS. Commit `feat: add search and the lists of folders`.

### Task 12: UI: feeds and settings

**Files:** `ui/src/{feeds,starter,settings}/`; tests beside them.

**Interfaces:** Produces for Task 13 `FeedRow`, which takes `folderItems?: ReactNode` for its menu, `FirstRun`, and `MoveFeeds`, the part with "Import" and "Export".

- [ ] **Step 1:** Write failing tests: without feeds, the first screen offers topics and reading languages, chosen from the language of the app, and still lets the user paste an address or import a file; each topic shows how many feeds it has in the chosen languages; "Start" with nothing chosen is not possible; afterwards Home shows that articles are on their way.
- [ ] **Step 2:** Write failing tests for adding: text that is no address searches podcasts and shows titles and authors, only after Enter; `blocked_address` offers "Allow this address", which calls `allowPrivateFeed`; the hint names what can be pasted.
- [ ] **Step 3:** Write failing tests for the menu of a feed: "Always load the full page", missing when `canLoadPages` is false; "Private feed", with one sentence on what it does; "Check for new articles", with "As in the app", "Automatic" and the fixed intervals; and for "Import" and "Export" with "Include private feeds": the report uses plurals, and cancelling shows nothing.
- [ ] **Step 4:** Write failing tests for intervals: each feed shows the one in use, such as "Every 30 minutes", with "automatic" when it is; a paused feed shows until when, in the format of the language; Settings has "Check for new articles" with "Automatic" chosen at first, one sentence on what it does, and a note that a feed can have its own.
- [ ] **Step 5:** Implement, run the three checks of `ui/`. Expected: PASS. Commit `feat: add starter lists, podcasts, OPML and intervals`.

### Task 13: UI: folders

**Needs Tasks 11 and 12 merged.**

**Files:** `ui/src/folders/{Tree,FolderRow,MoveTo,RemoveFolder}.tsx`, `ui/src/folders/useTree.ts`, `ui/src/feeds/{FeedsScreen.tsx,useFeeds.ts}`, `ui/src/home/Main.tsx`; tests beside them.

**Interfaces:** Consumes `FeedRow`, `FirstRun`, `MoveFeeds` and `openFolder`.

- [ ] **Step 1:** Write failing tests for the tree: nested lists in the order of the store, not by name; a feed in two folders is in both; a folder opens and closes with `aria-expanded`, all are open at first, and it stays that way until the app is closed; a folder without a name shows "Untitled"; 32 levels fit at 900 pixels, because the indent stops growing after the sixth; 500 feeds render without a delay that is felt.
- [ ] **Step 2:** Write failing tests for the keyboard: Up and Down move between rows, Right and Left open and close a folder, Enter on a folder opens its articles, Option with Up or Down moves a row among its neighbours, and the focus follows it. The same is in the menu of each row, as "Move up" and "Move down". None of these keys works while a menu or a field has the focus.
- [ ] **Step 3:** Write failing tests for changes: "New folder" and "Rename" ask for a name in a dialog, and an empty one cannot be stored; "Move to" lists the folders with their path and "Top level", can be searched, and leaves out what is not allowed; "Also show in" adds a place, and "Remove from this folder" is there only for a feed with more than one; a change shows at once, and goes back with a message when it is not stored.
- [ ] **Step 4:** Write failing tests for removing: an empty folder goes at once; one that is not empty asks, with "Keep the feeds" as the first choice and the number of feeds that would be unsubscribed in the other; Escape changes nothing; removing a feed says so when it stands in several folders, and Undo brings it back to all.
- [ ] **Step 5:** Implement with the dialog, menu and command parts in `components/ui`. Check in English, Spanish and Portuguese that no text is cut at 900 pixels.
- [ ] **Step 6:** Run the three checks of `ui/`. Expected: PASS. Commit `feat: show folders on the feeds screen`.

### Task 14: The whole app

- [ ] **Step 1:** Run 008 to 011 together, from a copy of a real version 7 database, and compare feeds, articles and states before and after. The feeds have the order that the list had.
- [ ] **Step 2:** In a new data folder with the real network, follow one of each source from the table above, and read an article of each. Also paste the address of a YouTube feed, and check that it works as an ordinary feed and that a video opens the original page.
- [ ] **Step 3:** Run `examples/starters.rs`. Give the owner the list of starter feeds to approve.
- [ ] **Step 4:** Measure start, memory, the size of the database and the time of `catch_up`, and compare with `docs/research/phase-1b-first-use.md`. Do what that file left for an unlocked screen: scrolling, animations, messages that leave after Undo, the mark of a chosen setting, and the mockup at 1440 pixels.
- [ ] **Step 5:** Fix what breaks normal use. Write the rest in `docs/research/phase-1c-first-use.md`.
- [ ] **Step 6:** Tick 1c and "Original pages are kept" in the roadmap, log the owner's answers in `docs/decisions.md`, add "Lead", "Discussion", "Folder", "Place" and "Interval" to the glossary, update sections 6 to 8 of the design, and add the text that the owner approved to `docs/security.md`. Commit `docs: record phase 1c`.

## How it is tested without the network

- A source is a function from a link or an answer to data, so its tests build a `Response` by hand. Samples are handwritten in the shape of the real answers, with invented content.
- `Refresher` takes its sources as a value. Tests give it one that points to `wiremock` on this computer, with that port allowed.
- The store is tested on real SQLite files, including databases of versions 7 and 8 made by SQL in the test.
- Dialogs sit behind a trait, and the UI runs on `sampleApi`.
- Only `examples/read.rs`, `examples/starters.rs` and Task 14 use the network, by hand.

## What `docs/security.md` would need

Its text is the owner's to approve. This plan does not change it.

- **OPML files:** limits on size, depth, outlines and tags; no document types or external entities; only http and https; an import never allows a private address. A tree has at most 32 levels, and reading it ends whatever sync brings.
- **Answers of sources:** a source's request goes through the same fetcher and limits; an address found in an answer is as hostile as any link. A source may make at most 30 further requests for a feed.
- **Article hijacking:** the exact rule of Task 5. New accepted risk: when no source is on the article's own site, a hostile feed's title and excerpt can show until the page is loaded, with that feed's name beside them.
- **Private addresses:** allowed for one feed, one host and one port, after a native dialog, with a fetcher of its own. Images there stay blocked.
- **Private feeds:** how likely secrets are detected, that this can miss some, and that an export with them asks in a native dialog.
- **Search:** terms are quoted and passed as parameters; limits on length, terms and time.
- **Original pages:** untrusted HTML at rest, never sent to the UI, with a limit when it is decompressed.
- **The dialog plugin:** used by Rust only, no permission for the window, and the file system plugin that it depends on is not registered.
- **YouTube:** the player, its frame and its accepted risk are described there but paused.
- **Privacy:** Apple learns podcast searches; Google learns which items of Hacker News's front page were looked up, which are the same for everyone.

## Open items of 1a and 1b

| Item | Where |
|---|---|
| Original pages kept for 30 days (1b, Task 5, step 3b) | Task 6 |
| One function in core for a whole refresh | Task 4 |
| Memory of hostile list feeds | Task 4, choice 10 |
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
4. Import the OPML file of another reader, see its folders, export it again, and compare. Move a feed to another folder with the keyboard, and read one folder.
5. Set the app to check every 3 hours and one feed to every 15 minutes, and see on each feed which one is in use.
6. Search for a word with and without its accent, and for something marked as done last week.
7. Turn on "Always load the full page" for a feed that shows too little, and read the whole article.
