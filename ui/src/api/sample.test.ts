import { expect, test, vi } from "vitest";
import { createSampleApi } from "./sample";
import { type SampleArticle, sampleArticles } from "./sample-articles";
import type { Block, BlockKind, Inline, TreeNode, VideoRef } from "./types";

/** Every block, inline and kind name in an article, however deeply nested. */
function names(blocks: Block[]): string[] {
  const found: string[] = [];
  const visit = (value: unknown) => {
    if (Array.isArray(value)) value.forEach(visit);
    else if (value && typeof value === "object") {
      for (const [key, inner] of Object.entries(value)) {
        if (/^[A-Z]/.test(key)) found.push(key);
        visit(inner);
      }
    } else if (value === "Divider" || value === "LineBreak") found.push(value);
  };
  visit(blocks);
  return found;
}

type Name<T> = T extends string ? T : keyof T;
const every: Record<Name<BlockKind> | Name<Inline> | Name<VideoRef>, true> = {
  Paragraph: true, Heading: true, List: true, Quote: true, Code: true, Image: true, Table: true,
  Divider: true, Collapsible: true, Video: true, Audio: true, Text: true, Strong: true,
  Emphasis: true, Link: true, LineBreak: true, Sub: true, Sup: true, YouTube: true, File: true,
};

function many(count: number): SampleArticle[] {
  return Array.from({ length: count }, (_, i) => ({
    ...sampleArticles[0]!,
    id: `many-${i}`,
    date: new Date(Date.UTC(2026, 0, 1) + i * 60_000).toISOString(),
  }));
}

test("there are at least 40 varied articles in three languages", () => {
  expect(sampleArticles.length).toBeGreaterThanOrEqual(40);
  expect(new Set(sampleArticles.map((a) => a.id)).size).toBe(sampleArticles.length);
  const languages = sampleArticles.map((a) => a.language);
  for (const language of ["en", "es", "pt"]) {
    expect(languages.filter((l) => l === language).length).toBeGreaterThanOrEqual(10);
  }
  expect(sampleArticles.some((a) => a.language === "ar" && /\p{Script=Arabic}/u.test(a.title))).toBe(true);
  expect(sampleArticles.some((a) => a.title.length >= 300)).toBe(true);
  expect(sampleArticles.some((a) => /\S{60,}/.test(a.title))).toBe(true);
  expect(new Set(sampleArticles.flatMap((a) => names(a.blocks)))).toEqual(new Set(Object.keys(every)));
});

test("markup in an article is ordinary text", () => {
  expect(JSON.stringify(sampleArticles)).toContain("<img src=x onerror=alert(1)>");
});

test("blocks are numbered in reading order, nested ones included", () => {
  for (const article of sampleArticles) {
    const ids = [...JSON.stringify(article.blocks).matchAll(/"id":(\d+)/g)].map((m) => Number(m[1]));
    expect(ids).toEqual(ids.map((_, i) => i));
  }
});

test("Home has up to 10 picks from important feeds, and the rest newest first", async () => {
  const api = createSampleApi();
  const home = await api.home(null);
  expect(home.priority).toHaveLength(10);
  expect(home.priority.every((card) => card.reason?.code === "important_feed")).toBe(true);
  expect(home.rest.every((card) => card.reason === null)).toBe(true);
  expect(home.canShowMore).toBe(true);
  const dates = home.rest.map((card) => card.date);
  expect(dates).toEqual([...dates].sort().reverse());
  const more = await api.morePriority();
  expect(more.priority.length).toBeGreaterThan(10);
});

test("the rest comes in pages of 100 without gaps, also when items are done meanwhile", async () => {
  const api = createSampleApi(many(260));
  const first = await api.home(null);
  expect(first.rest).toHaveLength(100);
  await api.setDone(first.rest.at(-1)!.id, true);
  const second = await api.home(first.next);
  const third = await api.home(second.next);
  expect(third.next).toBeNull();
  const ids = [first, second, third].flatMap((page) => page.rest.map((card) => card.id));
  expect(new Set(ids).size).toBe(250);
  expect(ids).toHaveLength(250);
});

test("done leaves both lists and can be undone; opening marks as read", async () => {
  const api = createSampleApi();
  const id = (await api.home(null)).priority[0]!.id;
  await api.setDone(id, true);
  expect((await api.home(null)).priority.map((card) => card.id)).not.toContain(id);
  await api.setDone(id, false);
  expect((await api.home(null)).priority[0]).toMatchObject({ id, read: false });
  await api.openArticle(id, true);
  expect((await api.home(null)).priority[0]!.read).toBe(true);
});

test("saved articles stay when their feed is removed", async () => {
  const api = createSampleApi();
  const feed = (await api.feeds())[0]!;
  const card = (await api.home(null)).priority.concat((await api.home(null)).rest)
    .find((c) => c.site === feed.title)!;
  await api.setSaved(card.id, true);
  await api.removeFeed(feed.id);
  expect((await api.saved(null)).items.map((c) => c.id)).toContain(card.id);
  expect((await api.feeds()).map((f) => f.id)).not.toContain(feed.id);
  const home = await api.home(null);
  expect([...home.priority, ...home.rest].some((c) => c.site === feed.title && !c.saved)).toBe(false);
});

test("a restored feed has its importance, its articles and their states again", async () => {
  const api = createSampleApi();
  const before = [await api.feeds(), await api.home(null)];
  const feed = (await api.feeds()).find(({ important }) => important)!;
  await api.removeFeed(feed.id);
  expect(await api.feeds()).not.toContainEqual(feed);
  const callback = vi.fn();
  api.onArticlesChanged(callback);
  await api.restoreFeed(feed.id);
  expect(callback).toHaveBeenCalledOnce();
  expect([await api.feeds(), await api.home(null)]).toEqual(before);
  // One that is there already is what was asked for.
  await expect(api.restoreFeed(feed.id)).resolves.toBeUndefined();
  await expect(api.restoreFeed("nothing")).rejects.toBe("not_found");
});

test("links and images are listed once each", async () => {
  const api = createSampleApi();
  for (const { id } of sampleArticles) {
    const { links, images } = await api.openArticle(id, true);
    expect(new Set(links).size).toBe(links.length);
    expect(new Set(images).size).toBe(images.length);
  }
  const all = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  expect(all.some((article) => article.links.length > 1)).toBe(true);
  expect(all.some((article) => article.images.length > 1)).toBe(true);
  expect(all.some((article) => article.isExcerpt)).toBe(true);
});

test("failures reject with a code", async () => {
  const api = createSampleApi();
  await expect(api.openArticle("nothing", true)).rejects.toBe("not_found");
  const views = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  const { id, links } = views.find((view) => view.links.length > 1)!;
  await expect(api.openLink(id, 0, links[0]!)).resolves.toBeUndefined();
  await expect(api.openLink(id, 0, links[1]!)).rejects.toBe("not_found");
  await expect(api.openLink(id, 999, links[0]!)).rejects.toBe("not_found");
  await expect(api.addFeed("not a link")).rejects.toBe("invalid_link");
  await expect(api.addFeed("file:///etc/passwd")).rejects.toBe("invalid_link");
  await expect(api.addFeed("http://localhost/feed")).rejects.toBe("blocked_address");
  await expect(api.addFeed("https://too-large.example/")).rejects.toBe("too_large");
});

test("a new feed is listed, and changes are announced", async () => {
  const api = createSampleApi();
  const callback = vi.fn();
  const stop = api.onArticlesChanged(callback);
  const feed = await api.addFeed("https://new.example/feed");
  expect(await api.feeds()).toContainEqual(feed);
  expect(callback).toHaveBeenCalledOnce();
  stop();
  await api.refresh();
  expect(callback).toHaveBeenCalledOnce();
});

test("settings are kept and clamped like in Rust", async () => {
  const api = createSampleApi();
  const settings = await api.settings();
  settings.theme = "dark";
  settings.reader = { ...settings.reader, size: 1000, width: -1, spacing: 9.5 };
  const saved = await api.saveSettings(settings);
  expect(saved.reader).toMatchObject({ size: 26, width: 48, spacing: 2 });
  expect(await api.settings()).toEqual(saved);
});

/** The tree as text: folders with what they hold, and feeds by their ID. */
const outline = (nodes: TreeNode[]): unknown[] =>
  nodes.map((node) => (node.type === "feed" ? node.feedId : { [node.name]: outline(node.children) }));
const cardsOf = (page: { items: { id: string }[] }) => page.items.map(({ id }) => id);

test("folders can be made, renamed, moved, removed and restored", async () => {
  const api = createSampleApi();
  const before = outline(await api.folders());
  const callback = vi.fn();
  api.onArticlesChanged(callback);
  const outer = await api.createFolder(null, " Outer ");
  const inner = await api.createFolder(outer, "Inner");
  await api.moveNode("desk", inner, null);
  await api.renameFolder(inner, "Renamed");
  expect(outline(await api.folders())).toContainEqual({ Outer: [{ Renamed: ["desk"] }] });
  expect(callback).toHaveBeenCalledTimes(4);
  await api.moveNode("cafe", inner, "desk");
  expect(outline(await api.folders())).toContainEqual({ Outer: [{ Renamed: ["cafe", "desk"] }] });

  const full = await api.folders();
  await api.removeFolder(inner);
  expect(outline(await api.folders())).toContainEqual({ Outer: ["cafe", "desk"] });
  await api.restoreFolder(inner);
  expect(await api.folders()).toEqual(full);
  await expect(api.restoreFolder(inner)).rejects.toBe("not_found");
  await api.removeFolder(outer);
  await api.removeFolder(inner);
  expect(outline(await api.folders())).toHaveLength(before.length);
});

test("a change of folders that makes no sense is refused", async () => {
  const api = createSampleApi();
  const outer = await api.createFolder(null, "Outer");
  const inner = await api.createFolder(outer, "Inner");
  const before = await api.folders();
  await expect(api.createFolder(null, " ")).rejects.toBe("not_allowed");
  await expect(api.renameFolder(outer, "")).rejects.toBe("not_allowed");
  await expect(api.moveNode(outer, inner, null)).rejects.toBe("not_allowed");
  await expect(api.moveNode(outer, outer, null)).rejects.toBe("not_allowed");
  await expect(api.removePlace("desk")).rejects.toBe("not_allowed");
  await expect(api.createFolder("nothing", "a")).rejects.toBe("not_found");
  await expect(api.moveNode("nothing", null, null)).rejects.toBe("not_found");
  await expect(api.moveNode("desk", "nothing", null)).rejects.toBe("not_found");
  await expect(api.moveNode("desk", null, inner)).rejects.toBe("not_found");
  expect(await api.folders()).toEqual(before);
});

test("a feed can stand in two folders, and leaves all of them when it is removed", async () => {
  const api = createSampleApi();
  const places = (nodes: TreeNode[]): string[] =>
    nodes.flatMap((node) => (node.type === "folder" ? places(node.children) : node.feedId === "query" ? [node.id] : []));
  const [first, second, ...others] = places(await api.folders());
  expect(second).toBeDefined();
  expect(others).toEqual([]);
  await api.removeFeed("query");
  expect(places(await api.folders())).toEqual([]);
  await api.restoreFeed("query");
  expect(places(await api.folders())).toEqual([first, second]);
  await api.removePlace(first!);
  expect(places(await api.folders())).toEqual([second]);
});

test("a list has the articles of a feed or a folder, and its counts agree", async () => {
  const api = createSampleApi();
  const folder = (await api.folders()).find((node) => node.type === "folder")!;
  const list = { type: "folder", id: folder.id } as const;
  const { items } = await api.articlesIn(list, null);
  const unread = await api.unread();
  expect(items.length).toBeGreaterThan(5);
  expect(unread.folders[folder.id]).toBe(items.length);
  const feed = { type: "feed", id: items[0]!.feeds[0]! } as const;
  const own = await api.articlesIn(feed, null);
  expect(own.items.every((card) => card.feeds.includes(feed.id))).toBe(true);
  expect(unread.feeds[feed.id]).toBe(own.items.length);

  const { at, count } = await api.doneAll(list, null);
  expect(count).toBe(items.length);
  expect((await api.articlesIn(list, null)).items).toEqual([]);
  expect((await api.unread()).folders[folder.id]).toBe(0);
  await api.undoDoneAll(at);
  expect(cardsOf(await api.articlesIn(list, null))).toEqual(cardsOf({ items }));
  await expect(api.articlesIn({ type: "feed", id: "nothing" }, null)).rejects.toBe("not_found");
  await expect(api.doneAll({ type: "folder", id: "nothing" }, null)).rejects.toBe("not_found");
});

test("search finds words in titles and texts, also in what is done", async () => {
  const api = createSampleApi();
  const { id, title } = (await api.home(null)).rest[0]!;
  await api.setDone(id, true);
  expect(cardsOf(await api.search(title.toUpperCase(), null))).toContain(id);
  expect((await api.search("zzzz nothing", null)).items).toEqual([]);
  expect((await api.search("  ", null)).items).toEqual([]);
});

test("the choices for a feed are kept", async () => {
  const api = createSampleApi();
  const desk = async () => (await api.feeds()).find(({ id }) => id === "desk")!;
  expect(await desk()).toMatchObject({ checkedEvery: 30, interval: null });
  await api.setFeedPrivate("desk", true);
  await api.setFeedFullPage("desk", true);
  await api.setFeedInterval("desk", "h12");
  await api.renameFeed("desk", " Mine ");
  expect(await desk()).toMatchObject({
    private: true, fullPage: true, interval: "h12", checkedEvery: 720, title: "Mine", ownTitle: "Desk Software", named: true,
  });
  await api.setFeedInterval("desk", null);
  await api.saveSettings({ ...(await api.settings()), interval: "h1" });
  await api.renameFeed("desk", null);
  expect(await desk()).toMatchObject({ interval: null, checkedEvery: 60, title: "Desk Software", named: false });
  await expect(api.renameFeed("nothing", "a")).rejects.toBe("not_found");
});

test("feeds come from starter lists, podcasts, files and the own network", async () => {
  const api = createSampleApi();
  const count = async () => (await api.feeds()).length;
  const before = await count();
  const topics = await api.starterTopics();
  const wanted = topics[0]!.feeds.filter(({ language }) => language === "es").length;
  expect(await api.addStarter([topics[0]!.id], ["es"])).toBe(wanted);
  expect(await api.addStarter([topics[0]!.id], ["es"])).toBe(0);
  expect(await count()).toBe(before + wanted);

  const [podcast] = await api.findPodcasts("radio");
  expect(await api.addFeed(podcast!.link)).toMatchObject({ named: false });
  expect(await api.findPodcasts("zzzz")).toEqual([]);

  const imported = (await api.importFeeds())!;
  expect(imported.added).toBeGreaterThan(0);
  expect(await count()).toBe(before + wanted + 1 + imported.added);
  expect(await api.importFeeds()).toMatchObject({ added: 0 });
  const hidden = (await api.feeds()).filter((feed) => feed.private).length;
  expect(hidden).toBeGreaterThan(0);
  expect(await api.exportFeeds(false)).toEqual({ leftOut: hidden, tooLarge: false });
  expect(await api.exportFeeds(true)).toEqual({ leftOut: 0, tooLarge: false });

  expect(await api.allowPrivateFeed("http://nas.example:8080/feed")).toMatchObject({ title: "nas.example" });
  await expect(api.allowPrivateFeed("nonsense")).rejects.toBe("invalid_link");
});

test("an article of two feeds is in both lists, and stays while one of them is there", async () => {
  const api = createSampleApi();
  const { rest, priority } = await api.home(null);
  const shared = [...priority, ...rest].find(({ feeds }) => feeds.length === 2)!;
  const { sources } = await api.openArticle(shared.id, true);
  expect(sources).toHaveLength(2);
  await expect(api.openDiscussion(shared.id, 1, sources[1]!.discussion!)).resolves.toBeUndefined();
  for (const id of shared.feeds) {
    expect(cardsOf(await api.articlesIn({ type: "feed", id }, null))).toContain(shared.id);
  }
  await api.removeFeed(shared.feeds[1]!);
  expect(cardsOf(await api.articlesIn({ type: "feed", id: shared.feeds[0]! }, null))).toContain(shared.id);
  await api.removeFeed(shared.feeds[0]!);
  expect(cardsOf(await api.search(shared.title, null))).toEqual([]);
});

test("each thing that can be missing is in an article, together with its reason", async () => {
  const api = createSampleApi();
  const views = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  expect(new Set(views.map(({ missing }) => missing))).toEqual(new Set([null, "article", "update", "pictures", "page"]));
  expect(views.every(({ missing, pageError }) => (missing === null) === (pageError === null))).toBe(true);
});

test("a discussion opens by its position and address", async () => {
  const api = createSampleApi();
  const views = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  const { id, sources } = views.find((view) => view.sources[0]!.points)!;
  const { discussion } = sources[0]!;
  await expect(api.openDiscussion(id, 0, discussion!)).resolves.toBeUndefined();
  await expect(api.openDiscussion(id, 1, discussion!)).rejects.toBe("not_found");
  await expect(api.openDiscussion(id, 0, "https://other.example/")).rejects.toBe("not_found");
  // Some have no points, and most no discussion.
  expect(views.some((view) => view.sources[0]!.discussion && view.sources[0]!.points === null)).toBe(true);
  expect(views.some((view) => view.sources[0]!.discussion === null)).toBe(true);
});

test("one article has an episode, which goes on where it was left", async () => {
  const api = createSampleApi();
  const views = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  const [view, ...others] = views.filter(({ episode }) => episode);
  expect(others).toEqual([]);
  expect(view!.episode).toEqual({ hash: expect.stringMatching(/^[0-9a-f]{8}$/), seconds: 3723, position: 0 });
  await api.savePosition(view!.id, 754.9);
  expect((await api.openArticle(view!.id, false)).episode!.position).toBe(754);
  await api.savePosition(view!.id, -3.5);
  expect((await api.openArticle(view!.id, false)).episode!.position).toBe(0);
  await api.savePosition(view!.id, 1e300);
  expect((await api.openArticle(view!.id, false)).episode!.position).toBe(2 ** 32 - 1);
  for (const seconds of [NaN, Infinity]) await expect(api.savePosition(view!.id, seconds)).rejects.toBe("unknown");
  await expect(api.savePosition("none", 1)).rejects.toBe("not_found");
  await expect(api.mediaProblem(view!.id, "episode", view!.episode!.hash)).resolves.toBeNull();
});

test("each source of a player has a number of its own", async () => {
  const api = createSampleApi();
  expect([await api.nextMediaLoad(), await api.nextMediaLoad()]).toEqual([1, 2]);
});

test("only files of sound and video can be played, each by its position", async () => {
  const api = createSampleApi();
  const views = await Promise.all(sampleArticles.map(({ id }) => api.openArticle(id, true)));
  const media = views.filter((view) => view.media.length > 0);
  // Videos of YouTube and links to a video are no files.
  expect(media.map(({ title }) => title)).toEqual([
    "Tauri plugins from scratch: a menu bar timer", "Episode 112: why local-first is hard to sync",
  ]);
  for (const { media: hashes } of media) expect(hashes).toEqual([expect.stringMatching(/^[0-9a-f]{8}$/)]);
});

test("the speed stays in its limits, and opening at login is remembered", async () => {
  const api = createSampleApi();
  const settings = await api.settings();
  expect(settings).toMatchObject({ keep_running: true, playback_speed: 1 });
  expect((await api.saveSettings({ ...settings, playback_speed: 9 })).playback_speed).toBe(3);
  expect((await api.saveSettings({ ...settings, playback_speed: 0 })).playback_speed).toBe(0.5);
  expect(await api.launchAtLogin()).toBe(false);
  expect(await api.setLaunchAtLogin(true)).toBe(true);
  expect(await api.launchAtLogin()).toBe(true);
});
