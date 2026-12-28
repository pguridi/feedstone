import type {
  Api, ArticleSource, CatalogueFeed, ArticleView, Card, ErrorCode, FeedInfo, Interval, ListId, Podcast, Replacement, Settings, StarterTopic, UpdateInfo,
} from ".";
import { type SampleArticle, sampleArticles, sampleFeed, sampleFeeds, walk } from "./sample-articles";
import { followedAtFirst, sampleCatalogue, sampleLook, sampleSuggestions, sampleTopics, silentSite } from "./sample-catalogue";
import { createSampleFolders } from "./sample-folders";
import { isErrorCode } from "./errors";
import { readerLimits, speedLimits } from "./types";

const PAGE = 100;
const PICKS = 10;
const updateInfo: UpdateInfo = { version: "0.1.0", channel: "stable", ready: null };

const minutes: Record<Interval, number> = {
  automatic: 30, m15: 15, m30: 30, h1: 60, h3: 180, h12: 720, h24: 1440,
};
const podcasts: Podcast[] = [
  { title: "Radio Compiler", author: "Ada Byte", link: "https://radio-compiler.example/feed" },
  { title: "La radio del código", author: "Eva Nube", link: "https://radio-codigo.example/feed" },
  { title: "Papo de Dados", author: "Rui Tabela", link: "https://papo.example/feed" },
];
const topics: StarterTopic[] = [
  {
    id: "programming", feeds: [
      { title: "Compiler Weekly", language: "en" },
      { title: "Semana del Código", language: "es" },
      { title: "Código da Semana", language: "pt" },
    ],
  },
  { id: "science", feeds: [{ title: "Lab Letters", language: "en" }, { title: "Cartas del Laboratorio", language: "es" }] },
  { id: "space", feeds: [{ title: "Orbit Report", language: "en" }] },
];

/** What the site of `paper_boats` names once it is asked. */
const found: Replacement = { title: "Paper Boats, New Harbour", host: "new.paper-boats.example", link: "https://new.paper-boats.example/feed" };

const fail = (code: ErrorCode) => Promise.reject(code);
const clamp = (value: number, [min, max]: readonly [number, number]) => Math.min(max, Math.max(min, value));

function webUrl(link: string): URL | null {
  const url = URL.parse(link);
  return url && /^https?:$/.test(url.protocol) ? url : null;
}

/** Whether an article has every word, whatever their case. */
function matches(article: SampleArticle, query: string) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  let text = [article.title, ...article.authors, ...article.tags].join("\n");
  walk(article.blocks, ({ Text }) => {
    if (typeof Text === "string") text += `\n${Text}`;
  });
  text = text.toLowerCase();
  return words.length > 0 && words.every((word) => text.includes(word));
}

/** No sample can be played, so any hash is as good. */
const sampleHash = (position: number) => position.toString(16).padStart(8, "0");

/** The addresses and number of words in an article, which Rust works out in the real app. */
function describe({ blocks, comment }: SampleArticle) {
  const links = new Set<string>();
  const images = new Set<string>();
  const media: string[] = [];
  let wordCount = 0;
  // Those of the comment come last.
  walk([blocks, comment?.blocks], (object) => {
    const { Link, Image, Audio, File } = object as {
      Link?: { url: string; text?: unknown };
      Image?: { src: string };
      Audio?: unknown;
      File?: unknown;
    };
    // A video can also be a `Link`, but without text: it opens the original page.
    if (Link?.text) links.add(Link.url);
    if (Image) images.add(Image.src);
    if (Audio || File) media.push(sampleHash(media.length));
  });
  walk(blocks, ({ Text }) => {
    if (typeof Text === "string") wordCount += Text.split(/\s+/).filter(Boolean).length;
  });
  return { links: [...links], images: [...images], media, wordCount };
}

/**
 * An API that keeps everything in memory, for the browser and for tests. Each call makes an
 * independent one.
 *
 * To see a failure, add a feed whose address starts with its code: `https://too-large.example/`.
 *
 * With `isSilent`, only `refresh` announces a change. Then a screen that forgets to load again what
 * it changed itself shows the old state.
 *
 * With `emptyPages`, a search first gives that many pages without results, as the store does while
 * it looks through old articles that are not indexed yet.
 */
export function createSampleApi(
  articles: SampleArticle[] = sampleArticles, { isSilent = false, emptyPages = 0 }: { isSilent?: boolean; emptyPages?: number } = {},
): Api {
  const feeds = sampleFeeds.map((feed) => ({ ...feed }));
  const removed = new Set<string>();
  const items = articles
    .map((article) => ({ ...article, read: false, saved: false, done: false, position: 0 }))
    .sort((a, b) => b.date.localeCompare(a.date));
  type Item = (typeof items)[number];
  const folders = createSampleFolders();
  /** What was marked as done together, by the moment. */
  const doneTogether = new Map<string, Item[]>();
  const picks = new Set<string>();
  const listeners = new Set<() => void>();
  let settings: Settings = {
    language: "auto",
    theme: "auto",
    layout: "one_list",
    reader: { font: "serif", size: 18, width: 66, spacing: 1.6, background: "auto" },
    check_updates: true,
    reading: [],
    interval: "automatic",
    closed_folders: [],
    keep_running: true,
    playback_speed: 1,
  };
  let opensAtLogin = false;
  let lastLoad = 0;

  const feedOf = (item: Item) => feeds.find((feed) => feed.id === item.feed)!;
  const copies = (item: Item) => (item.also ? [item, item.also] : [item]);
  const feedIds = (item: Item) => copies(item).map(({ feed }) => feed);
  const followedIds = (item: Item) => feedIds(item).filter((id) => !removed.has(id));
  const isFollowed = (item: Item) => followedIds(item).length > 0;
  const isListed = (item: Item) => !item.done && isFollowed(item);
  const sourcesOf = (item: Item): ArticleSource[] =>
    copies(item).map(({ feed, discussion, points }) => ({
      title: feeds.find(({ id }) => id === feed)!.title, discussion: discussion ?? null, points: points ?? null,
    }));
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
    done: item.done,
    reason: picks.has(item.id) ? { code: "important_feed" } : null,
    feeds: feedIds(item),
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
    checkedEvery: minutes[feed.interval ?? settings.interval],
  });
  const present = () => feeds.filter((feed) => !removed.has(feed.id));
  const tellAll = () => listeners.forEach((listener) => listener());
  const announce = () => {
    if (!isSilent) tellAll();
  };

  async function change<T extends { id: string }>(list: T[], id: string, values: Partial<T>) {
    const found = list.find((entry) => entry.id === id);
    if (!found) return fail("not_found");
    Object.assign(found, values);
  }

  async function changeFeed(id: string, values: Partial<FeedInfo>) {
    if (removed.has(id)) return fail("not_found");
    await change(feeds, id, values);
    announce();
  }

  /** Whether it is new. */
  function subscribe(id: string, title: string, site = id) {
    const known = feeds.find((feed) => feed.id === id);
    if (!known) {
      feeds.push(sampleFeed(id, title, { site }));
      return true;
    }
    if (known.stopped) Object.assign(known, { stopped: null, lastError: null });
    if (!removed.delete(id)) return false;
    // It starts anew, without what was chosen for it. Only a private one stays private.
    Object.assign(known, sampleFeed(id, known.ownTitle, {
      site: known.site, host: known.host, canLoadPages: known.canLoadPages, private: known.private,
    }));
    folders.forgetPlaces(id);
    return true;
  }

  /** The ID that a feed of the catalogue has when it is followed. */
  const idOf = ({ id }: CatalogueFeed) => (Object.hasOwn(followedAtFirst, id) ? followedAtFirst[id]! : `catalogue:${id}`);
  const isPresent = (id: string) => present().some((feed) => feed.id === id);
  const inCatalogue = (id: string) => sampleCatalogue.find((feed) => feed.id === id);
  function follow(feed: CatalogueFeed) {
    return subscribe(idOf(feed), feed.title, `https://${feed.host}/`);
  }

  /** What `findReplacement` answered. */
  const offered = new Map<string, Replacement>();
  /** How to take back each replacement, by its old feed. */
  const replaced = new Map<string, () => void>();
  function stoppedFeed(id: string) {
    const feed = present().find((one) => one.id === id && one.stopped);
    if (!feed) throw "not_found" satisfies ErrorCode;
    return feed;
  }

  function addFeed(url: URL) {
    const id = feeds.find((feed) => feed.site === `${url.origin}/`)?.id ?? `${url.origin}/`;
    subscribe(id, url.hostname);
    announce();
    return info(feeds.find((feed) => feed.id === id)!);
  }

  /** Runs a change of the folders. Those throw a code, which rejects here. */
  async function changeFolders<T>(run: () => T): Promise<T> {
    listFolders();
    const answer = run();
    announce();
    return answer;
  }
  const listFolders = () => folders.list(present().map(({ id }) => id));

  function feedsIn(list: ListId): Set<string> {
    if (list.type === "folder") return folders.feedsOf(list.id);
    if (!isPresent(list.id)) throw "not_found" satisfies ErrorCode;
    return new Set([list.id]);
  }
  const isListedIn = (item: Item, inside: Set<string>) =>
    !item.done && followedIds(item).some((id) => inside.has(id));
  const listedIn = (inside: Set<string>) => items.filter((item) => isListedIn(item, inside));
  const countUnread = (inside: Set<string>) => listedIn(inside).filter((item) => !item.read).length;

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
        opening: "",
        site: feedOf(item).title,
        url: `${feedOf(item).site}${id}`,
        published: item.date,
        updated: item.updated ?? null,
        isExcerpt: item.isExcerpt ?? false,
        pageError: item.without?.pageError ?? null,
        missing: item.without?.missing ?? null,
        sources: sourcesOf(item),
        comment: item.comment ?? null,
        episode: item.episode ? { hash: sampleHash(0), seconds: item.episode.seconds, position: item.position } : null,
        ...describe(item),
      };
    },
    setDone: (id, done) => change(items, id, { done }),
    setSaved: (id, saved) => change(items, id, { saved }),
    openOriginal: (id) => change(items, id, {}),
    openLink: async (articleId, link, url) => {
      const item = items.find((entry) => entry.id === articleId);
      if (!item || describe(item).links[link] !== url) return fail("not_found");
    },
    feeds: async () => present().map(info),
    addFeed: async (link) => {
      const url = webUrl(link);
      if (!url) return fail("invalid_link");
      if (url.hostname === "localhost") return fail("blocked_address");
      const code = url.hostname.split(".")[0]!.replaceAll("-", "_");
      if (isErrorCode(code)) return fail(code);
      return addFeed(url);
    },
    removeFeed: async (id) => {
      removed.add(id);
      announce();
    },
    restoreFeed: async (id) => {
      if (!feeds.some((feed) => feed.id === id)) return fail("not_found");
      if (removed.delete(id)) announce();
    },
    setFeedImportant: (id, important) => changeFeed(id, { important }),
    setFeedPrivate: (id, isPrivate) => changeFeed(id, { private: isPrivate }),
    setFeedFullPage: (id, fullPage) => changeFeed(id, { fullPage }),
    setFeedInterval: (id, interval) => changeFeed(id, { interval }),
    renameFeed: async (id, name) => {
      const own = feeds.find((feed) => feed.id === id)?.ownTitle ?? "";
      const title = name?.trim();
      return changeFeed(id, { title: title || own, named: Boolean(title) });
    },
    // The dialog is always accepted.
    allowPrivateFeed: async (link) => {
      const url = webUrl(link);
      return url ? addFeed(url) : fail("invalid_link");
    },
    unread: async () => {
      const counts: Record<string, number> = {};
      const count = (nodes: ReturnType<typeof listFolders>) => {
        for (const node of nodes) {
          if (node.type === "feed") continue;
          counts[node.id] = countUnread(folders.feedsOf(node.id));
          count(node.children);
        }
      };
      count(listFolders());
      const own = present().map(({ id }) => [id, countUnread(new Set([id]))]);
      return { feeds: Object.fromEntries(own), folders: counts, unchecked: 0 };
    },
    search: async (query, cursor) => {
      const looked = /^empty (\d+)$/.exec(cursor ?? "empty 0")?.[1];
      if (looked && Number(looked) < emptyPages) return { items: [], next: `empty ${Number(looked) + 1}`, indexing: true };
      return {
        ...page(looked ? null : cursor, (item) => (item.saved || isFollowed(item)) && matches(item, query)),
        indexing: emptyPages > 0,
      };
    },
    findPodcasts: async (text) => {
      const wanted = text.trim().toLowerCase();
      return podcasts.filter(({ title, author }) => wanted && `${title}\n${author}`.toLowerCase().includes(wanted));
    },
    catalogue: async () => structuredClone({
      topics: sampleTopics,
      feeds: sampleCatalogue.map((feed) => ({ ...feed, followed: isPresent(idOf(feed)) ? idOf(feed) : null })),
      suggestions: sampleSuggestions
        .filter(({ id }) => !isPresent(idOf(inCatalogue(id)!)))
        .map(({ id, because }) => ({ id, because: because.filter(isPresent) }))
        .filter(({ because }) => because.length > 0),
    }),
    followCatalogue: async (ids) => {
      const added = ids.flatMap((id) => inCatalogue(id) ?? []).filter(follow);
      if (added.length > 0) announce();
      return added.length;
    },
    lookAtCatalogue: async (id) => {
      const feed = inCatalogue(id);
      if (!feed) return fail("not_found");
      return id === silentSite ? fail("timeout") : sampleLook(feed);
    },
    retryFeed: async (id, accept) => {
      const feed = stoppedFeed(id);
      if (feed.lastError !== "other_feed" || !accept) return fail(feed.lastError ?? "unknown");
      await changeFeed(id, { stopped: null, lastError: null });
      return info(feed);
    },
    findReplacement: async (id) => {
      const { stopped } = stoppedFeed(id);
      const replacement = id === "paper_boats" ? found : stopped!.replacement;
      if (replacement) offered.set(id, replacement);
      return structuredClone(replacement);
    },
    replaceFeed: async (id, link) => {
      const old = stoppedFeed(id);
      const next = [old.stopped!.replacement, offered.get(id)].find((one) => one?.link === link);
      if (!next) return fail("not_found");
      const known = sampleCatalogue.find(({ host }) => host === next.host);
      const newId = known ? idOf(known) : `replacement:${next.host}`;
      const wasThere = !subscribe(newId, next.title, `https://${next.host}/`);
      const feed = feeds.find((one) => one.id === newId)!;
      const wasPrivate = feed.private;
      feed.private ||= old.private;
      if (!wasThere) {
        const { important, interval, fullPage, named } = old;
        Object.assign(feed, {
          important, interval, fullPage, named, title: named ? old.title : feed.ownTitle,
        });
        listFolders();
        folders.copyPlaces(id, newId);
      }
      removed.add(id);
      replaced.set(id, () => {
        if (!wasPrivate) feed.private = false;
        if (!wasThere) removed.add(newId);
        removed.delete(id);
      });
      announce();
      return { feed: info(feed), wasThere };
    },
    undoReplace: async (id) => {
      const undo = replaced.get(id);
      if (!undo) return isPresent(id) ? undefined : fail("not_found");
      undo();
      replaced.delete(id);
      announce();
    },
    starterTopics: async () => structuredClone(topics),
    addStarter: async (ids, languages) => {
      const wanted = topics.filter(({ id }) => ids.includes(id)).flatMap((topic) => topic.feeds)
        .filter(({ language }) => languages.includes(language));
      const added = wanted.filter(({ title }) => subscribe(`starter:${title}`, title, "https://starter.example/"));
      announce();
      return added.length;
    },
    // As if a file with these was chosen. One is there already, and one has a bad address.
    importFeeds: async () => {
      const added = ["Imported One", "Imported Two"].filter((title) =>
        subscribe(`imported:${title}`, title, "https://imported.example/"));
      announce();
      return { added: added.length, present: 3 - added.length, skipped: 1 };
    },
    exportFeeds: async (includePrivate) => ({
      leftOut: includePrivate ? 0 : present().filter((feed) => feed.private || feed.atHome).length,
      tooLarge: false,
    }),
    openDiscussion: async (articleId, source, url) => {
      const item = items.find((entry) => entry.id === articleId);
      if (!item || sourcesOf(item)[source]?.discussion !== url) return fail("not_found");
    },
    folders: async () => listFolders(),
    createFolder: (parent, name) => changeFolders(() => folders.create(parent, name)),
    renameFolder: (id, name) => changeFolders(() => folders.rename(id, name)),
    moveNode: (id, folder, before) => changeFolders(() => folders.move(id, folder, before)),
    removePlace: (id) => changeFolders(() => folders.removePlace(id)),
    removeFolder: (id) => changeFolders(() => folders.removeFolder(id)),
    restoreFolder: (id) => changeFolders(() => folders.restoreFolder(id)),
    articlesIn: async (list, cursor) => {
      const inside = feedsIn(list);
      // No article arrives here later, so one moment is enough.
      return { ...page(cursor, (item) => isListedIn(item, inside)), moment: cursor === null ? "0" : null };
    },
    doneAll: async (list) => {
      const done = listedIn(feedsIn(list));
      done.forEach((item) => (item.done = true));
      const at = new Date().toISOString();
      doneTogether.set(at, [...(doneTogether.get(at) ?? []), ...done]);
      announce();
      return { at, count: done.length };
    },
    undoDoneAll: async (at) => {
      doneTogether.get(at)?.forEach((item) => (item.done = false));
      doneTogether.delete(at);
      announce();
    },
    refresh: async () => tellAll(),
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
        playback_speed: clamp(next.playback_speed, speedLimits),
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
    savePosition: async (articleId, seconds) => {
      // On the way to Rust these become null, which is refused.
      if (!Number.isFinite(seconds)) return fail("unknown");
      return change(items, articleId, { position: clamp(Math.trunc(seconds), [0, 2 ** 32 - 1]) });
    },
    mediaProblem: async () => null,
    setPlaying: async () => {},
    launchAtLogin: async () => opensAtLogin,
    setLaunchAtLogin: async (on) => (opensAtLogin = on),
    closeMedia: async () => {},
    nextMediaLoad: async () => ++lastLoad,
    onUpdateChanged: () => () => {},
    onCheckUpdatesChosen: () => () => {},
    onPauseChosen: () => () => {},
  };
}

export const sampleApi = createSampleApi();
