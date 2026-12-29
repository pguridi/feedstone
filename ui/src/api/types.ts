// Generated from crates/desktop/src/api.rs. Do not edit: see its test.

export type Home = { priority: Array<Card>, rest: Array<Card>, 
/**
 * Where the next page of `rest` starts.
 */
next: string | null, canShowMore: boolean, };

export type Page = { items: Array<Card>, next: string | null, };

export type ListPage = { items: Array<Card>, next: string | null, 
/**
 * What the list stands for, to give to `doneAll`. Only on the first page.
 */
moment: string | null, };

export type SearchPage = { items: Array<Card>, next: string | null, 
/**
 * Whether articles from before are still being indexed, so that some may be missing.
 */
indexing: boolean, };

export type Card = { id: string, 
/**
 * Of an article without a title, its first words. Empty when it has none either.
 */
title: string, site: string, author: string | null, date: string, tags: Array<string>, read: boolean, saved: boolean, 
/**
 * Only in Saved and in a search: the other lists leave it out.
 */
done: boolean, reason: Reason | null, 
/**
 * The IDs of the feeds that have it.
 */
feeds: Array<string>, 
/**
 * The icon of the feed whose words are shown, never beside the name of another site.
 * A file of 64 hex digits, whose address is `feedstone-image://localhost/small/<file>`. `null` for a letter.
 */
icon: string | null, 
/**
 * The same for its picture. `null` when it has none, when it was not made yet, and when the user wants none.
 */
thumbnail: string | null, };

export type CardPictures = { id: string, 
/**
 * Whose icon and thumbnail these are, as in `Card`.
 */
site: string, icon: string | null, thumbnail: string | null, };

export type Reason = { "code": "important_feed" } | { "code": "topic", topic: string, };

export type ArticleView = { id: string, 
/**
 * Empty when it has none.
 */
title: string, 
/**
 * Its first words when it has no title, as in `Card`. Its blocks say them too.
 */
opening: string, authors: Array<string>, site: string, url: string | null, 
/**
 * A time, or only a day such as `2026-12-27` when the source gave no exact time.
 */
published: string | null, 
/**
 * Like `published`.
 */
updated: string | null, language: string | null, tags: Array<string>, 
/**
 * The topics of its feed: IDs of the list in `Topics`.
 */
topics: Array<string>, wordCount: number, saved: boolean, done: boolean, isExcerpt: boolean, 
/**
 * Why the page of the article could not be loaded. `null` while it loads and after it did.
 */
pageError: PageError | null, 
/**
 * What is not shown because of `page_error`. `null` exactly when that is.
 */
missing: Missing | null, 
/**
 * The feeds that have it. The UI opens a discussion by its position here.
 */
sources: Array<ArticleSource>, blocks: Array<Block>, 
/**
 * What a feed says itself about this text of another site.
 */
comment: Comment | null, 
/**
 * As in `Card`.
 */
icon: string | null, 
/**
 * Each distinct address once, also those of the comment. The UI opens a link by its position here.
 */
links: Array<string>, 
/**
 * The same for images. The UI loads one by its position here.
 */
images: Array<string>, 
/**
 * The episode of a podcast. Its address stays in Rust, because it may hold a token.
 */
episode: Episode | null, 
/**
 * The hashes of the addresses of the blocks `Audio` and `Video` with a file, in their order and
 * also inside other blocks, those of the comment last. The UI plays one by its position here.
 */
media: Array<string>, 
/**
 * Which earlier or waiting version this is, for `openLink` and the address of a picture. `null` for
 * what the article shows.
 */
version: string | null, history: ArticleHistory, };

export type ArticleHistory = { 
/**
 * How many there are, with the shown one. 0 when that is the only one, and in an old version.
 */
count: number, 
/**
 * When the shown text took the place of an earlier one.
 */
updatedAt: string | null, 
/**
 * The version that "See what changed" compares with the shown text: the one that waits, or else an
 * earlier one.
 */
compareWith: string | null, waiting: Waiting | null, };

export type Waiting = { 
/**
 * That of the version.
 */
id: string, seenAt: string, why: "saved" | "short", };

export type VersionInfo = { 
/**
 * `null` for the one that is shown.
 */
id: string | null, 
/**
 * When it came, or came back.
 */
seenAt: string, source: "feed" | "page", isNewest: boolean, 
/**
 * The first of its source that is kept.
 */
isFirst: boolean, isRead: boolean, isSaved: boolean, };

export type Comparison = { "type": "lines", lines: Array<Line>, 
/**
 * Whether any piece was removed or added. Otherwise at most lines were split or joined, or
 * have an `OtherChange`.
 */
hasChangedWords: boolean, } | { "type": "too_different" };

export type Line = { kind: LineKind, pieces: Array<Piece>, 
/**
 * What else changed in the line.
 */
other: OtherChange | null, };

export type LineKind = "title" | { "heading": number } | "paragraph" | "item" | "quote" | "code" | "cell" | "caption";

export type OtherChange = "indent" | "script" | "link_site";

export type Piece = { how: How, text: string, };

export type How = "same" | "removed" | "added";

export type Comment = { 
/**
 * The name of the feed, which can call itself anything.
 */
feed: string, 
/**
 * The host that answered with the feed, with the owner on a shared one, such as `medium.com/@ana`.
 * `null` for a feed that the user marked as private, or one at home.
 */
host: string | null, language: string | null, blocks: Array<Block>, 
/**
 * That of the feed, as in `Card`.
 */
icon: string | null, };

export type Episode = { 
/**
 * That of its address, with 8 hex digits. It changes when the address does.
 */
hash: string, 
/**
 * How long the feed says that it is.
 */
seconds: number | null, 
/**
 * How many seconds of it the user heard.
 */
position: number, };

export type Missing = "article" | "update" | "pictures" | "page";

export type ArticleSource = { title: string, 
/**
 * Where people talk about it.
 */
discussion: string | null, points: number | null, };

export type FeedInfo = { id: string, 
/**
 * The name that the user or a file gave it, or else `ownTitle`.
 */
title: string, 
/**
 * What the feed calls itself, or the host of its address.
 */
ownTitle: string, named: boolean, site: string | null, important: boolean, private: boolean, 
/**
 * Whether it is on this computer or the home network. Exports leave it out then, as if it were private.
 */
atHome: boolean, 
/**
 * The host of its address. `null` for a feed that is private or at home.
 */
host: string | null, fullPage: boolean, 
/**
 * Whether the feed allows to load the pages of its articles.
 */
canLoadPages: boolean, 
/**
 * The choice of the user. `null` is as the app does.
 */
interval: Interval | null, 
/**
 * In minutes: the interval in use.
 */
checkedEvery: number, 
/**
 * Until when its server asked for no more visits. `null` when there is no pause.
 */
pausedUntil: string | null, lastError: ErrorCode | null, 
/**
 * Set when it failed for so long that it is asked only once a month.
 */
stopped: Stopped | null, 
/**
 * As in `Card`.
 */
icon: string | null, 
/**
 * The topics that count for it now: IDs of the list in `Topics`.
 */
topics: Array<string>, 
/**
 * The choice of the user.
 */
topicChoice: FeedTopic, 
/**
 * Whether it has none only because its address may have another owner now.
 */
lostTopics: boolean, };

export type Stopped = { 
/**
 * When it began to fail.
 */
since: string, 
/**
 * Whether `findReplacement` has a site to look at.
 */
canLook: boolean, 
/**
 * A feed of the catalogue from the same site.
 */
replacement: Replacement | null, };

export type Replacement = { title: string, host: string, 
/**
 * For `replaceFeed`.
 */
link: string, };

export type Replaced = { feed: FeedInfo, 
/**
 * Whether the user followed it already. It then keeps its own folders and settings.
 */
wasThere: boolean, };

export type FeedTopic = { "type": "automatic" } | { "type": "none" } | { "type": "topic", id: string, };

export type Topics = { 
/**
 * The whole list, in its order. The names of topics everywhere come from here.
 */
all: Array<CatalogueTopic>, 
/**
 * All that follow have IDs of the list, and `without` those of feeds.
 */
chosen: Array<string>, 
/**
 * Topics of the user's feeds that no chosen one includes.
 */
suggested: Array<string>, 
/**
 * How many of the user's feeds each topic has, with those of the topics below it. None is left out.
 */
feeds: { [key in string]: number }, 
/**
 * The user's feeds without a topic.
 */
without: Array<string>, };

export type Catalogue = { 
/**
 * Each one stands behind its parent.
 */
topics: Array<CatalogueTopic>, feeds: Array<CatalogueFeed>, suggestions: Array<Suggestion>, };

export type CatalogueTopic = { id: string, 
/**
 * `null` on the first of the two levels.
 */
parent: string | null, name: Texts, };

export type CatalogueFeed = { id: string, title: string, 
/**
 * That of its site. The UI never gets the address.
 */
host: string, description: Texts, 
/**
 * The main one first.
 */
topics: Array<string>, language: ReadingLanguage, 
/**
 * As in ISO 3166-1, when it matters to a reader.
 */
country: string | null, kind: Kind, rhythm: Rhythm, text: "whole" | "excerpts", 
/**
 * Whether it is offered on the first run.
 */
firstRun: boolean, 
/**
 * The ID of the feed when the user follows it.
 */
followed: string | null, 
/**
 * The name of the icon that ships with the app. A followed feed may have another one in `FeedInfo`. `null`
 * also when the address of a followed feed has a new owner.
 */
icon: string | null, };

export type Texts = { en: string, es: string, pt: string, };

export type Kind = "newspaper" | "magazine" | "blog" | "podcast" | "institution" | "newsletter" | "community";

export type Rhythm = "many_daily" | "daily" | "weekly" | "monthly" | "rarely";

export type Suggestion = { id: string, 
/**
 * One or two feeds that the user follows, by the ID of the feed.
 */
because: Array<string>, };

export type LookEntry = { 
/**
 * Its first words when it has no title. Empty when it has neither.
 */
title: string, published: string | null, };

export type Unread = { feeds: Record<string, number>, folders: Record<string, number>, 
/**
 * Feeds that were never asked, whatever the answer.
 */
unchecked: number, };

export type ListId = { "type": "folder", id: string, } | { "type": "feed", id: string, };

export type TreeNode = { "type": "folder", id: string, name: string, children: Array<TreeNode>, } | { "type": "feed", id: string, feedId: string, };

export type DoneAll = { at: string, count: number, };

export type Podcast = { title: string, author: string, 
/**
 * For `addFeed`.
 */
link: string, };

export type ImportReport = { added: number, present: number, skipped: number, };

export type ExportReport = { 
/**
 * Private feeds that are not in the file.
 */
leftOut: number, 
/**
 * Whether the file is larger than what feedstone reads. It is whole.
 */
tooLarge: boolean, };

export type Settings = { language: "auto" | "en" | "es" | "pt", theme: "auto" | "light" | "dark", layout: "one_list" | "three_panes", reader: { font: "serif" | "serif_alt" | "sans" | "mono", 
/**
 * In pixels.
 */
size: number, 
/**
 * In characters.
 */
width: number, 
/**
 * Line height.
 */
spacing: number, background: "auto" | "white" | "sepia" | "night", }, 
/**
 * Whether the app looks for updates by itself.
 */
check_updates: boolean, 
/**
 * The languages that the user reads, each once. Empty until they choose.
 */
reading: Array<ReadingLanguage>, 
/**
 * How often feeds are checked that have no choice of their own.
 */
interval: Interval, 
/**
 * The IDs of the folders that are closed in the tree, each once.
 */
closed_folders: Array<string>, 
/**
 * Whether the app stays open without a window, to look for new articles.
 */
keep_running: boolean, 
/**
 * How fast episodes play.
 */
playback_speed: number, 
/**
 * Whether lists show a small picture beside an article. Without, none is loaded for them.
 */
list_pictures: boolean, };

export type Interval = "automatic" | "m15" | "m30" | "h1" | "h3" | "h12" | "h24";

export type ReadingLanguage = "en" | "es" | "pt";

export type ErrorCode = "not_a_feed" | "invalid_link" | "blocked_address" | "not_found" | "gone" | "other_feed" | "network" | "timeout" | "too_large" | "refused" | "server" | "storage" | "too_new" | "not_opml" | "not_allowed" | "too_soon" | "no_ranges" | "not_media" | "changed" | "unknown";

export type SyncStatus = { 
/**
 * `null` when none is connected.
 */
server: { kind: "freshrss" | "miniflux", address: string, 
/**
 * Who logs in there.
 */
name: string, 
/**
 * Why nothing is synced until the user acts. `null` when nothing is wrong.
 */
waits: "no_password" | "no_access" | "refused" | "other_kind" | null, 
/**
 * The user has yet to choose what the first sync does, or has to choose anew. Until then no feed and no mark
 * goes in either direction.
 */
needsChoice: boolean, } | null, 
/**
 * The password of a server that was disconnected may still be stored. It is deleted at the next start.
 */
passwordLeft: boolean, };

export type Connecting = { "type": "connected" } | { "type": "suggestion", address: string, };

export type FirstSync = { 
/**
 * To give to `chooseFirstSync`, so that the choice counts only for this server and login.
 */
connection: string, 
/**
 * How many feeds the user follows, and how many the server has.
 */
here: number, there: number, 
/**
 * How many of ours the server has.
 */
shared: number, 
/**
 * How many come from the server with either choice. Give it to `chooseFirstSync` too.
 */
new: number, 
/**
 * The IDs of our feeds that "Bring both together" sends to the server. The screen lists them.
 */
toSend: Array<string>, 
/**
 * Those that it sends later, once they have answered.
 */
unanswered: Array<string>, 
/**
 * How many of ours the server never gets, because they are private or at home.
 */
leftOut: number, };

export type FirstChoice = "both" | "take";

export type TakenFeeds = { 
/**
 * How many feeds the user follows since then.
 */
added: number, 
/**
 * How many wait for the user: see `ServerFeeds`.
 */
waiting: number, };

export type ServerFeeds = { 
/**
 * To give back with each answer.
 */
connection: string, 
/**
 * The IDs of our feeds that are no longer on the server. They stay until the user answers.
 */
gone: Array<string>, 
/**
 * Feeds that are only on the server, because more than 100 new ones came in 7 days.
 */
waiting: Array<{ id: string, 
/**
 * All that is shown of its address, which can hold a token.
 */
host: string, }>, 
/**
 * Those that are private or at home here, and that the server has or may have: they came from there, or were not
 * private when they were sent. They can only be removed there.
 */
knownPrivate: Array<string>, 
/**
 * Those of ours that the server did not take, however often they were sent. They stay only here.
 */
notTaken: Array<string>, 
/**
 * Those of ours that the server seems to lack, though it has one with the same title at the same site. Nobody
 * can tell whether they are one feed, so both are here until the user removes one.
 */
maybeSame: Array<{ 
/**
 * The ID of the one that the server seems to lack.
 */
feed: string, 
/**
 * The IDs of up to 3 that the server has.
 */
others: Array<string>, }>, };

export type SyncError = ErrorCode | "needs_https" | "wrong_login" | "unknown_server" | "moved" | "no_access" | "no_secret_store" | "not_connected" | "waits";

export type AiStatus = { connections: Array<AiConnection>, 
/**
 * Only those for which somebody was chosen.
 */
jobs: Array<AiJob>, 
/**
 * For all keys at the known providers together, in billionths of a dollar.
 */
monthLimit: number, used: Array<AiUse>, 
/**
 * The feeds whose articles go to an AI outside this computer only if the user allows it.
 */
feeds: Array<AiFeed>, 
/**
 * The key of an AI that was disconnected may still be stored. It is deleted at the next start.
 */
keyLeft: boolean, };

export type AiConnection = { id: string, provider: AiProvider, address: string, hasKey: boolean, 
/**
 * On this computer, so that nothing leaves it.
 */
isHere: boolean, 
/**
 * For a month. `null` when none was set.
 */
tokenLimit: number | null, 
/**
 * Why nothing is asked until the user acts. `null` when nothing is wrong.
 */
waits: AiProblem | null, 
/**
 * Until when automatic work waits by itself.
 */
pause: AiPause | null, };

export type AiPause = { until: string, why: AiProblem, };

export type AiProvider = "openai" | "anthropic" | "openrouter" | "own";

export type AiJobKind = "labels";

export type AiJob = { job: AiJobKind, 
/**
 * The ID of a connection, which can be disconnected.
 */
connection: string, 
/**
 * `null` for "Auto".
 */
model: string | null, automatic: boolean, 
/**
 * Why it does nothing until the user acts. `null` when nothing is wrong.
 */
waits: AiProblem | null, };

export type AiUse = { connection: string, 
/**
 * `null` for the tests of models, and for what nobody knows any more.
 */
job: AiJobKind | null, monthTokens: number, monthCost: number, todayTokens: number, todayCost: number, };

export type AiFeed = { id: string, title: string, allowed: boolean, };

export type AiModels = { 
/**
 * In the order of the provider.
 */
models: Array<AiModel>, 
/**
 * Why they are those of the last time. `null` when they are new.
 */
problem: AiError | null, };

export type AiModel = { id: string, name: string, isSuggested: boolean, 
/**
 * `null` when nobody told us.
 */
prices: AiPrices | null, 
/**
 * It is asked nothing until the user sets a limit in tokens.
 */
needsLimit: boolean, };

export type AiPrices = { input: number, output: number, };

export type AiLimit = { "type": "dollars", most: number, } | { "type": "tokens", connection: string, most: number | null, };

export type AiError = ErrorCode | AiProblem;

export type AiProblem = "needs_https" | "bad_key" | "no_list" | "moved" | "no_access" | "no_secret_store" | "no_key" | "not_connected" | "key_refused" | "account_not_allowed" | "no_choice" | "auto" | "job_paused" | "model_gone" | "needs_limit" | "no_cost" | "limit" | "busy" | "no_money" | "down" | "too_dear" | "model_failed";

export type UpdateInfo = { version: string, channel: "stable" | "dev" | "local", 
/**
 * The version that a restart brings. `null` when there is none.
 */
ready: string | null, };

export type UpdateError = "offline" | "unavailable" | "refused" | "not_installed";

export type PageError = ErrorCode | "home_page" | "other_page" | "not_a_page" | "subscribers_only" | "unusable";

export type Block = { 
/**
 * Position within this article version, counting nested blocks in reading order.
 */
id: number, kind: BlockKind, };

export type BlockKind = { "Paragraph": { text: Array<Inline>, } } | { "Heading": { level: number, text: Array<Inline>, } } | { "List": { ordered: boolean, items: Array<Array<Block>>, } } | { "Quote": { blocks: Array<Block>, } } | { "Code": { language: string | null, text: string, } } | { "Image": { src: string, alt: string, caption: Array<Inline>, } } | { "Table": { rows: Array<Array<Cell>>, } } | "Divider" | { "Collapsible": { summary: Array<Inline>, blocks: Array<Block>, } } | { "Video": { src: VideoRef, } } | { "Audio": Record<string, never> };

export type Cell = { header: boolean, text: Array<Inline>, };

export type VideoRef = { "YouTube": { id: string, } } | { "File": { src: string, } } | { "Link": { url: string, } };

export type Inline = { "Text": string } | { "Strong": Array<Inline> } | { "Emphasis": Array<Inline> } | { "Code": string } | { "Link": { url: string, text: Array<Inline>, } } | "LineBreak" | { "Sub": Array<Inline> } | { "Sup": Array<Inline> };

export const readerLimits = {
  size: [14, 26],
  width: [48, 90],
  spacing: [1.3, 2],
} as const;
export const speedLimits = [0.5, 3] as const;
