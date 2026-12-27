import { expect, test, vi } from "vitest";
import { createSampleApi } from "./sample";
import { type SampleArticle, sampleArticles } from "./sample-articles";
import type { Block, BlockKind, Inline, VideoRef } from "./types";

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
