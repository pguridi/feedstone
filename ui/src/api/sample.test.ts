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

test("feeds come from the catalogue, podcasts, files and the own network", async () => {
  const api = createSampleApi();
  const count = async () => (await api.feeds()).length;
  const before = await count();
  const ids = (await api.catalogue()).feeds.filter(({ firstRun, language }) => firstRun && language === "es").map(({ id }) => id);
  const wanted = ids.length;
  expect(await api.followCatalogue(ids)).toBe(wanted);
  expect(await api.followCatalogue(ids)).toBe(0);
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

test("the catalogue has 40 varied feeds in 6 topics", async () => {
  const { topics, feeds } = await createSampleApi().catalogue();
  expect([topics.length, feeds.length]).toEqual([6, 40]);
  expect(new Set(feeds.map(({ id }) => id)).size).toBe(40);
  const main = topics.filter(({ parent }) => parent === null).map(({ id }) => id);
  expect(main.length).toBeLessThan(6);
  for (const { parent } of topics) expect([null, ...main]).toContain(parent);
  for (const { id } of topics) expect(feeds.some((feed) => feed.topics.includes(id))).toBe(true);
  for (const feed of feeds) for (const id of feed.topics) expect(topics.map((topic) => topic.id)).toContain(id);
  const used = <K extends "language" | "rhythm" | "text" | "firstRun">(key: K) => new Set(feeds.map((feed) => feed[key]));
  expect(used("language")).toEqual(new Set(["en", "es", "pt"]));
  expect(used("rhythm")).toEqual(new Set(["many_daily", "daily", "weekly", "monthly", "rarely"]));
  expect(used("text")).toEqual(new Set(["whole", "excerpts"]));
  expect(used("firstRun")).toEqual(new Set([true, false]));
  expect(feeds.some(({ kind }) => kind === "podcast")).toBe(true);
  // What can break a row.
  expect(feeds.some(({ title }) => title.length >= 300)).toBe(true);
  expect(feeds.some(({ title }) => /^\p{Script=Arabic}/u.test(title))).toBe(true);
  expect(feeds.some(({ title }) => /^\p{Extended_Pictographic}/u.test(title))).toBe(true);
  expect(feeds.some(({ icon }) => icon === null)).toBe(true);
  for (const { icon } of feeds) if (icon) expect(icon).toMatch(/^[0-9a-f]{8}$/);
  // No address, only the host.
  expect(JSON.stringify(feeds)).not.toContain("://");
});

test("a feed of the catalogue can be followed, and is offered again after that ends", async () => {
  const api = createSampleApi();
  const callback = vi.fn();
  api.onArticlesChanged(callback);
  const followed = async (id: string) => (await api.catalogue()).feeds.find((feed) => feed.id === id)!.followed;
  const free = (await api.catalogue()).feeds.filter((feed) => feed.followed === null).slice(0, 2).map(({ id }) => id);
  const before = await api.feeds();
  expect(await api.followCatalogue([...free, free[0]!, "nothing", "constructor"])).toBe(2);
  expect(callback).toHaveBeenCalledOnce();
  expect(await api.followCatalogue(free)).toBe(0);
  expect(await api.followCatalogue(["nothing"])).toBe(0);
  expect(callback).toHaveBeenCalledOnce();
  expect(await api.feeds()).toHaveLength(before.length + 2);
  const id = (await followed(free[0]!))!;
  expect((await api.feeds()).map((feed) => feed.id)).toContain(id);
  await api.removeFeed(id);
  expect(await followed(free[0]!)).toBeNull();
  // One was in the feeds from the start.
  expect((await api.catalogue()).feeds.map((feed) => feed.followed)).toContain("query");
});

test("suggestions name feeds that are followed, and none of those is suggested", async () => {
  const api = createSampleApi();
  const { feeds, suggestions } = await api.catalogue();
  expect(suggestions).toHaveLength(6);
  expect(new Set(suggestions.map(({ because }) => because.length))).toEqual(new Set([1, 2]));
  const present = (await api.feeds()).map(({ id }) => id);
  for (const { id, because } of suggestions) {
    expect(feeds.find((feed) => feed.id === id)).toMatchObject({ followed: null });
    for (const feed of because) expect(present).toContain(feed);
  }
  await api.followCatalogue([suggestions[0]!.id]);
  expect((await api.catalogue()).suggestions.map(({ id }) => id)).not.toContain(suggestions[0]!.id);
  for (const id of present) await api.removeFeed(id);
  expect((await api.catalogue()).suggestions).toEqual([]);
});

test("a look gives at most 5 titles, and one site does not answer", async () => {
  const api = createSampleApi();
  const { feeds } = await api.catalogue();
  const looks = await Promise.allSettled(feeds.map(({ id }) => api.lookAtCatalogue(id)));
  const failed = looks.filter((look) => look.status === "rejected");
  expect(failed.map(({ reason }) => reason)).toEqual(["timeout"]);
  const entries = looks.flatMap((look) => (look.status === "fulfilled" ? [look.value] : []));
  expect(entries.every(({ length }) => length > 0 && length <= 5)).toBe(true);
  expect(entries.flat().some(({ published }) => published === null)).toBe(true);
  await expect(api.lookAtCatalogue("nothing")).rejects.toBe("not_found");
});

test("three feeds stopped: one can be replaced, one not yet, and one address has another feed", async () => {
  const feeds = (await createSampleApi().feeds()).filter(({ stopped }) => stopped);
  expect(feeds.map(({ lastError, stopped }) => [lastError, stopped!.replacement !== null, stopped!.canLook])).toEqual([
    ["gone", true, true], ["not_found", false, true], ["other_feed", false, true],
  ]);
});

test("a stopped feed that still fails stays stopped, and one can be accepted", async () => {
  const api = createSampleApi();
  const [gone, , other] = (await api.feeds()).filter(({ stopped }) => stopped);
  await expect(api.retryFeed(gone!.id, false)).rejects.toBe("gone");
  await expect(api.retryFeed(gone!.id, true)).rejects.toBe("gone");
  await expect(api.retryFeed(other!.id, false)).rejects.toBe("other_feed");
  expect(await api.feeds()).toContainEqual(other);
  const back = await api.retryFeed(other!.id, true);
  expect(back).toMatchObject({ id: other!.id, stopped: null, lastError: null });
  expect(await api.feeds()).toContainEqual(back);
  await expect(api.retryFeed("nothing", true)).rejects.toBe("not_found");
  await api.removeFeed(gone!.id);
  await expect(api.retryFeed(gone!.id, true)).rejects.toBe("not_found");
});

test("a replacement takes the places and choices, and can be taken back", async () => {
  const api = createSampleApi();
  const [gone, missing, other] = (await api.feeds()).filter(({ stopped }) => stopped);
  await api.setFeedImportant(gone!.id, true);
  const folder = await api.createFolder(null, "Old");
  await api.moveNode(gone!.id, folder, null);
  const before = [await api.feeds(), outline(await api.folders())];
  const { link, title } = gone!.stopped!.replacement!;
  await expect(api.replaceFeed(gone!.id, "https://evil.example/feed")).rejects.toBe("not_found");
  await expect(api.replaceFeed("nothing", link)).rejects.toBe("not_found");
  await expect(api.replaceFeed("desk", link)).rejects.toBe("not_found");
  expect([await api.feeds(), outline(await api.folders())]).toEqual(before);

  const { feed, wasThere } = await api.replaceFeed(gone!.id, link);
  expect(feed).toMatchObject({ title, important: true, stopped: null, lastError: null });
  expect(wasThere).toBe(false);
  expect((await api.feeds()).map(({ id }) => id)).not.toContain(gone!.id);
  expect(outline(await api.folders())).toContainEqual({ Old: [feed.id] });
  await api.undoReplace(gone!.id);
  expect([await api.feeds(), outline(await api.folders())]).toEqual(before);
  await expect(api.undoReplace(gone!.id)).resolves.toBeUndefined();
  await expect(api.undoReplace("nothing")).rejects.toBe("not_found");

  // One site names another feed, but only after it was asked for.
  const found = (await api.findReplacement(missing!.id))!;
  expect(await api.findReplacement(other!.id)).toBeNull();
  await expect(api.findReplacement("desk")).rejects.toBe("not_found");
  await expect(createSampleApi().replaceFeed(missing!.id, found.link)).rejects.toBe("not_found");
  const { feed: there } = await api.replaceFeed(missing!.id, found.link);
  expect(there.title).toBe(found.title);
});

test("a feed that is followed again starts anew, and only a private one stays private", async () => {
  const api = createSampleApi();
  const other = (await api.feeds()).find(({ lastError }) => lastError === "other_feed")!;
  const find = async (id: string) => (await api.feeds()).find((feed) => feed.id === id);
  await api.setFeedImportant(other.id, true);
  // Still followed: only what stopped it is over.
  await api.addFeed(other.site!);
  expect(await find(other.id)).toEqual({
    ...other, important: true, stopped: null, lastError: null,
    // Its address may have a new owner.
    topics: [], topicChoice: { type: "automatic" }, lostTopics: true,
  });

  const [suggestion] = (await api.catalogue()).suggestions;
  const catalogueId = suggestion!.id;
  await api.followCatalogue([catalogueId]);
  const id = (await api.catalogue()).feeds.find((feed) => feed.id === catalogueId)!.followed!;
  const fresh = await find(id);
  const folder = await api.createFolder(null, "Mine");
  await api.moveNode(id, folder, null);
  await api.renameFeed(id, "My name");
  await api.setFeedImportant(id, true);
  await api.setFeedInterval(id, "h3");
  await api.setFeedFullPage(id, true);
  await api.setFeedPrivate(id, true);
  await api.removeFeed(id);
  expect(await api.followCatalogue([catalogueId])).toBe(1);
  expect(await find(id)).toEqual({ ...fresh, private: true });
  expect(outline(await api.folders())).toContainEqual({ Mine: [] });
  expect(outline(await api.folders())).toContain(id);
});

test("a replacement gets the name, the interval and the full page of the old feed", async () => {
  const api = createSampleApi();
  const gone = (await api.feeds()).find(({ stopped }) => stopped?.replacement)!;
  await api.renameFeed(gone.id, "My name");
  await api.setFeedInterval(gone.id, "h12");
  await api.setFeedFullPage(gone.id, true);
  const { feed } = await api.replaceFeed(gone.id, gone.stopped!.replacement!.link);
  expect(feed).toMatchObject({ title: "My name", named: true, interval: "h12", fullPage: true, private: false });
  expect(feed.ownTitle).toBe(gone.stopped!.replacement!.title);
});

test.each(["old", "new"])("a replacement is private when the %s feed was", async (which) => {
  const api = createSampleApi();
  const gone = (await api.feeds()).find(({ stopped }) => stopped?.replacement)!;
  const { title, link } = gone.stopped!.replacement!;
  if (which === "old") await api.setFeedPrivate(gone.id, true);
  else {
    const { id } = (await api.catalogue()).feeds.find((feed) => feed.title === title)!;
    await api.followCatalogue([id]);
    const followed = (await api.catalogue()).feeds.find((feed) => feed.id === id)!.followed!;
    await api.setFeedPrivate(followed, true);
    await api.removeFeed(followed);
  }
  expect((await api.replaceFeed(gone.id, link)).feed.private).toBe(true);
});

test("a link that was offered for one feed does not replace another", async () => {
  const api = createSampleApi();
  const [gone, missing] = (await api.feeds()).filter(({ stopped }) => stopped);
  const found = (await api.findReplacement(missing!.id))!;
  await expect(api.replaceFeed(gone!.id, found.link)).rejects.toBe("not_found");
  await expect(api.replaceFeed(missing!.id, gone!.stopped!.replacement!.link)).rejects.toBe("not_found");
});

test("a feed that is there already keeps its own choices when it replaces another", async () => {
  const api = createSampleApi();
  const gone = (await api.feeds()).find(({ stopped }) => stopped?.replacement)!;
  await api.setFeedImportant(gone.id, true);
  const { id } = (await api.catalogue()).feeds.find(({ title }) => title === gone.stopped!.replacement!.title)!;
  await api.followCatalogue([id]);
  await api.setFeedPrivate(gone.id, true);
  const before = await api.feeds();
  const { feed, wasThere } = await api.replaceFeed(gone.id, gone.stopped!.replacement!.link);
  expect([feed.important, feed.private, wasThere]).toEqual([false, true, true]);
  await api.undoReplace(gone.id);
  expect(await api.feeds()).toEqual(before);
});

const isFile = expect.stringMatching(/^[0-9a-f]{64}$/);

/** All cards of Home, page after page. */
async function allCards(api: ReturnType<typeof createSampleApi>) {
  const { priority, rest, next } = await api.home(null);
  const cards = [...priority, ...rest];
  for (let cursor = next; cursor;) {
    const page = await api.home(cursor);
    cards.push(...page.rest);
    cursor = page.next;
  }
  return cards;
}

test("one feed has no icon and one article has no picture", async () => {
  const api = createSampleApi();
  const feeds = await api.feeds();
  const without = feeds.filter(({ icon }) => icon === null);
  expect(without).toHaveLength(1);
  const icons = feeds.flatMap(({ icon }) => icon ?? []);
  for (const icon of icons) expect(icon).toEqual(isFile);
  expect(new Set(icons).size).toBe(icons.length);
  const cards = await allCards(api);
  expect(cards).toHaveLength(sampleArticles.length);
  expect(cards.filter(({ thumbnail }) => thumbnail === null)).toHaveLength(1);
  for (const { thumbnail } of cards) if (thumbnail !== null) expect(thumbnail).toEqual(isFile);
  // Everywhere the icon is that of the feed whose name stands beside it.
  for (const { id, site, icon } of cards) {
    expect(icon).toBe(feeds.find(({ title }) => title === site)!.icon);
    const { comment, ...article } = await api.openArticle(id, false);
    expect(article.icon).toBe(icon);
    if (comment) expect(comment.icon).toBe(feeds.find(({ title }) => title === comment.feed)!.icon);
  }
});

test("without pictures in lists the cards keep their icons", async () => {
  const api = createSampleApi();
  await api.saveSettings({ ...(await api.settings()), list_pictures: false });
  const cards = await allCards(api);
  expect(cards.every(({ thumbnail }) => thumbnail === null)).toBe(true);
  expect(cards.some(({ icon }) => icon !== null)).toBe(true);
});

test("the pictures of cards are those that a list gives", async () => {
  const api = createSampleApi();
  const { priority, rest } = await api.home(null);
  const cards = [...rest, ...priority];
  const pictures = await api.pictures([...cards.map(({ id }) => id), "unknown"]);
  expect(pictures).toHaveLength(cards.length);
  for (const { id, ...shown } of pictures) expect(cards.find((card) => card.id === id)).toMatchObject(shown);
});

test("turning the pictures off and on tells of pictures, and not of articles", async () => {
  const api = createSampleApi();
  const [articles, pictures] = [vi.fn(), vi.fn()];
  api.onArticlesChanged(articles);
  const stop = api.onPicturesChanged(pictures);
  const settings = await api.settings();
  const { rest } = await api.home(null);
  const thumbnails = async () => (await api.pictures(rest.map(({ id }) => id))).map(({ thumbnail }) => thumbnail);
  await api.saveSettings({ ...settings, list_pictures: false });
  expect(pictures).toHaveBeenCalledTimes(1);
  expect((await thumbnails()).every((file) => file === null)).toBe(true);
  await api.saveSettings({ ...settings, list_pictures: true, theme: "dark" });
  expect(pictures).toHaveBeenCalledTimes(2);
  expect((await thumbnails()).some((file) => file !== null)).toBe(true);
  await api.saveSettings({ ...settings, list_pictures: true });
  stop();
  await api.saveSettings({ ...settings, list_pictures: false });
  expect(pictures).toHaveBeenCalledTimes(2);
  expect(articles).not.toHaveBeenCalled();
});

test("topics are chosen from the list only, and count what is below them", async () => {
  const api = createSampleApi();
  await expect(api.setTopics(["space", "nonsense"])).rejects.toBe("not_allowed");
  await expect(api.setTopics(Array(10).fill("space"))).rejects.toBe("not_allowed");
  await expect(api.setFeedTopic("desk", { type: "topic", id: "nonsense" })).rejects.toBe("not_allowed");
  await expect(api.setFeedTopic("nobody", { type: "none" })).rejects.toBe("not_found");
  await api.setTopics(["food", "programming"]);
  const { chosen, suggested, feeds, without } = await api.topics();
  expect(chosen).toEqual(["programming", "food"]);
  expect(suggested).toEqual([]);
  expect(feeds).toEqual({ programming: 3, databases: 1, food: 2 });
  expect(without).toHaveLength(7);
});

test("new topics fill only the free places, and those that go change nothing", async () => {
  const api = createSampleApi();
  for (const { id } of await api.feeds()) await api.setFeedImportant(id, false);
  const picks = async () => (await api.home(null)).priority.map(({ id }) => id);
  const before = await picks();
  await api.setTopics(["programming"]);
  expect(await picks()).toEqual(before);
  const more = (await api.morePriority()).priority.filter(({ id }) => !before.includes(id));
  expect(more).toHaveLength(7);
  for (const { reason } of more) expect(reason).toEqual({ code: "topic", topic: "programming" });
  await api.setTopics([]);
  expect(await picks()).toHaveLength(17);
});

test("a sync server is connected until the user disconnects it", async () => {
  const api = createSampleApi();
  await expect(api.connectServer("nonsense", "ana", "made up")).rejects.toBe("invalid_link");
  expect(await api.syncStatus()).toEqual({ server: null, passwordLeft: false });
  expect(await api.connectServer("https://rss.example", "ana", "made up")).toEqual({ type: "connected" });
  expect((await api.syncStatus()).server).toMatchObject({ address: "https://rss.example/", name: "ana", needsChoice: true });
  const { connection, new: seen } = await api.compareServer();
  await api.chooseFirstSync(connection, "both", seen);
  expect((await api.syncStatus()).server!.needsChoice).toBe(false);
  await expect(api.chooseFirstSync(connection, "both", seen)).rejects.toBe("not_connected");
  await api.disconnectServer();
  expect((await api.syncStatus()).server).toBeNull();
});

test("an AI is connected, chosen and disconnected", async () => {
  const api = createSampleApi();
  await expect(api.connectAi("openai", null)).rejects.toBe("bad_key");
  await expect(api.setAiAutomatic("labels", true)).rejects.toBe("no_choice");
  expect(await api.connectAi("openai", "made up")).toEqual({ type: "connected" });
  const { id } = (await api.aiStatus()).connections[0]!;
  const { models } = await api.aiModels(id);
  expect(models.map((model) => model.isSuggested)).toEqual([true, false]);
  await api.chooseAiModel("labels", id, null);
  await expect(api.setAiAutomatic("labels", true)).rejects.toBe("auto");
  await api.chooseAiModel("labels", id, models[0]!.id);
  expect(await api.setAiAutomatic("labels", true)).toBe(true);
  await api.disconnectAi(id);
  const { connections, jobs } = await api.aiStatus();
  expect(connections).toEqual([]);
  expect(jobs).toMatchObject([{ automatic: false, waits: "not_connected" }]);
});
