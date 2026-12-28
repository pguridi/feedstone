import type { Api, ArticleView, Block, Card, ErrorCode, FeedInfo, Settings, UpdateInfo } from ".";
import { type SampleArticle, sampleArticles, sampleFeeds, walk } from "./sample-articles";
import { isErrorCode } from "./errors";
import { readerLimits } from "./types";

const PAGE = 100;
const PICKS = 10;
const updateInfo: UpdateInfo = { version: "0.1.0", channel: "stable", ready: null };

const fail = (code: ErrorCode) => Promise.reject(code);
const clamp = (value: number, [min, max]: readonly [number, number]) => Math.min(max, Math.max(min, value));

/** The addresses and number of words in an article, which Rust works out in the real app. */
function describe(blocks: Block[]) {
  const links = new Set<string>();
  const images = new Set<string>();
  let wordCount = 0;
  walk(blocks, (object) => {
    const { Text, Link, Image } = object as {
      Text?: string;
      Link?: { url: string; text?: unknown };
      Image?: { src: string };
    };
    if (Text) wordCount += Text.split(/\s+/).filter(Boolean).length;
    // A video can also be a `Link`, but without text: it opens the original page.
    if (Link?.text) links.add(Link.url);
    if (Image) images.add(Image.src);
  });
  return { links: [...links], images: [...images], wordCount };
}

/**
 * An API that keeps everything in memory, for the browser and for tests. Each call makes an
 * independent one.
 *
 * To see a failure, add a feed whose address starts with its code: `https://too-large.example/`.
 */
export function createSampleApi(articles: SampleArticle[] = sampleArticles): Api {
  const feeds = sampleFeeds.map((feed) => ({ ...feed }));
  const removed = new Set<string>();
  const items = articles
    .map((article) => ({ ...article, read: false, saved: false, done: false }))
    .sort((a, b) => b.date.localeCompare(a.date));
  type Item = (typeof items)[number];
  const picks = new Set<string>();
  const listeners = new Set<() => void>();
  let settings: Settings = {
    language: "auto",
    theme: "auto",
    layout: "one_list",
    reader: { font: "serif", size: 18, width: 66, spacing: 1.6, background: "auto" },
    check_updates: true,
  };

  const feedOf = (item: Item) => feeds.find((feed) => feed.id === item.feed)!;
  const isListed = (item: Item) => !item.done && !removed.has(item.feed);
  const candidates = () =>
    items.filter((item) => isListed(item) && feedOf(item).important && !picks.has(item.id));
  const pick = () => candidates().slice(0, PICKS).forEach((item) => picks.add(item.id));
  pick();

  const card = (item: Item): Card => ({
    id: item.id,
    title: item.title,
    site: feedOf(item).title,
    author: item.authors[0] ?? null,
    date: item.date,
    tags: item.tags,
    read: item.read,
    saved: item.saved,
    reason: picks.has(item.id) ? { code: "important_feed" } : null,
  });

  /** The cursor is the last item of the page before, which may have left the list since then. */
  function page(cursor: string | null, belongs: (item: Item) => boolean) {
    const start = cursor === null ? 0 : items.findIndex((item) => item.id === cursor) + 1;
    const found = items.slice(start).filter(belongs);
    const shown = found.slice(0, PAGE);
    return {
      items: shown.map(card),
      next: found.length > PAGE ? shown.at(-1)!.id : null,
    };
  }

  function home(cursor: string | null) {
    const rest = page(cursor, (item) => isListed(item) && !picks.has(item.id));
    return {
      priority: items.filter((item) => isListed(item) && picks.has(item.id)).map(card),
      rest: rest.items,
      next: rest.next,
      canShowMore: candidates().length > 0,
    };
  }

  const info = (feed: (typeof feeds)[number]): FeedInfo => ({
    ...feed,
    unread: items.filter((item) => item.feed === feed.id && isListed(item) && !item.read).length,
  });
  const announce = () => listeners.forEach((listener) => listener());

  async function change<T extends { id: string }>(list: T[], id: string, values: Partial<T>) {
    const found = list.find((entry) => entry.id === id);
    if (!found) return fail("not_found");
    Object.assign(found, values);
  }

  return {
    home: async (cursor) => home(cursor),
    saved: async (cursor) => page(cursor, (item) => item.saved),
    morePriority: async () => {
      pick();
      return home(null);
    },
    openArticle: async (id): Promise<ArticleView> => {
      const item = items.find((entry) => entry.id === id);
      if (!item) return fail("not_found");
      item.read = true;
      const { title, authors, language, tags, blocks, saved, done } = item;
      return {
        id, title, authors, language, tags, blocks, saved, done,
        site: feedOf(item).title,
        url: `${feedOf(item).site}${id}`,
        published: item.date,
        updated: item.updated ?? null,
        isExcerpt: item.isExcerpt ?? false,
        pageError: null,
        onlyPictures: false,
        ...describe(blocks),
      };
    },
    setDone: (id, done) => change(items, id, { done }),
    setSaved: (id, saved) => change(items, id, { saved }),
    openOriginal: (id) => change(items, id, {}),
    openLink: async (articleId, link, url) => {
      const item = items.find((entry) => entry.id === articleId);
      if (!item || describe(item.blocks).links[link] !== url) return fail("not_found");
    },
    feeds: async () => feeds.filter((feed) => !removed.has(feed.id)).map(info),
    addFeed: async (link) => {
      const url = URL.parse(link);
      if (!url || !/^https?:$/.test(url.protocol)) return fail("invalid_link");
      if (url.hostname === "localhost") return fail("blocked_address");
      const code = url.hostname.split(".")[0]!.replaceAll("-", "_");
      if (isErrorCode(code)) return fail(code);
      const site = `${url.origin}/`;
      let feed = feeds.find((entry) => entry.site === site);
      if (!feed) {
        feed = { id: site, title: url.hostname, site, important: false, lastError: null };
        feeds.push(feed);
      }
      removed.delete(feed.id);
      announce();
      return info(feed);
    },
    removeFeed: async (id) => {
      removed.add(id);
      announce();
    },
    restoreFeed: async (id) => {
      if (!feeds.some((feed) => feed.id === id)) return fail("not_found");
      if (removed.delete(id)) announce();
    },
    setFeedImportant: async (id, important) => {
      await change(feeds, id, { important });
      announce();
    },
    refresh: async () => announce(),
    settings: async () => structuredClone(settings),
    saveSettings: async (next) => {
      const { reader } = next;
      settings = structuredClone({
        ...next,
        reader: {
          ...reader,
          size: clamp(reader.size, readerLimits.size),
          width: clamp(reader.width, readerLimits.width),
          spacing: clamp(reader.spacing, readerLimits.spacing),
        },
      });
      return structuredClone(settings);
    },
    onArticlesChanged: (callback) => {
      listeners.add(callback);
      return () => listeners.delete(callback);
    },
    // As in a stable app that has the newest version.
    updateInfo: async () => updateInfo,
    checkForUpdates: async () => updateInfo,
    restartToUpdate: () => Promise.reject("unavailable"),
    onUpdateChanged: () => () => {},
    onCheckUpdatesChosen: () => () => {},
  };
}

export const sampleApi = createSampleApi();
