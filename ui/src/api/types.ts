// Generated from crates/desktop/src/api.rs. Do not edit: see its test.

export type Home = { priority: Array<Card>, rest: Array<Card>, 
/**
 * Where the next page of `rest` starts.
 */
next: string | null, canShowMore: boolean, };

export type Page = { items: Array<Card>, next: string | null, };

export type Card = { id: string, title: string, site: string, author: string | null, date: string, tags: Array<string>, read: boolean, saved: boolean, reason: Reason | null, };

export type Reason = { "code": "important_feed" };

export type ArticleView = { id: string, title: string, authors: Array<string>, site: string, url: string | null, 
/**
 * A time, or only a day such as `2026-12-27` when the source gave no exact time.
 */
published: string | null, 
/**
 * Like `published`.
 */
updated: string | null, language: string | null, tags: Array<string>, wordCount: number, saved: boolean, done: boolean, isExcerpt: boolean, 
/**
 * Why the page of the article could not be loaded. `null` while it loads and after it did.
 */
pageError: PageError | null, 
/**
 * Whether `page_error` leaves out only pictures: the feed has the whole text.
 */
onlyPictures: boolean, blocks: Array<Block>, 
/**
 * Each distinct address once. The UI opens a link by its position here.
 */
links: Array<string>, 
/**
 * Each distinct address once. The UI loads an image by its position here.
 */
images: Array<string>, };

export type FeedInfo = { id: string, title: string, site: string | null, important: boolean, unread: number, lastError: ErrorCode | null, };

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
check_updates: boolean, };

export type ErrorCode = "not_a_feed" | "invalid_link" | "blocked_address" | "not_found" | "network" | "timeout" | "too_large" | "refused" | "server" | "storage" | "too_new" | "unknown";

export type UpdateInfo = { version: string, channel: "stable" | "dev" | "local", 
/**
 * The version that a restart brings. `null` when there is none.
 */
ready: string | null, };

export type UpdateError = "offline" | "unavailable" | "refused" | "not_installed";

export type PageError = ErrorCode | "home_page" | "other_page" | "not_a_page";

export type Block = { 
/**
 * Position within this article version, counting nested blocks in reading order.
 */
id: number, kind: BlockKind, };

export type BlockKind = { "Paragraph": { text: Array<Inline>, } } | { "Heading": { level: number, text: Array<Inline>, } } | { "List": { ordered: boolean, items: Array<Array<Block>>, } } | { "Quote": { blocks: Array<Block>, } } | { "Code": { language: string | null, text: string, } } | { "Image": { src: string, alt: string, caption: Array<Inline>, } } | { "Table": { rows: Array<Array<Cell>>, } } | "Divider" | { "Collapsible": { summary: Array<Inline>, blocks: Array<Block>, } } | { "Video": { src: VideoRef, } } | { "Audio": { src: string, } };

export type Cell = { header: boolean, text: Array<Inline>, };

export type VideoRef = { "YouTube": { id: string, } } | { "File": { src: string, } } | { "Link": { url: string, } };

export type Inline = { "Text": string } | { "Strong": Array<Inline> } | { "Emphasis": Array<Inline> } | { "Code": string } | { "Link": { url: string, text: Array<Inline>, } } | "LineBreak" | { "Sub": Array<Inline> } | { "Sup": Array<Inline> };

export const readerLimits = {
  size: [14, 26],
  width: [48, 90],
  spacing: [1.3, 2],
} as const;
