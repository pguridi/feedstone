import { expect, test } from "vitest";
import { createSampleApi } from "./sample";
import { versionedArticles } from "./sample-versions";
import type { Comparison } from "./types";

const newApi = () => createSampleApi(versionedArticles);

function linesOf(comparison: Comparison) {
  if (comparison.type !== "lines") throw new Error("too different");
  return comparison.lines;
}

/** One of the two texts, put together again. */
const side = (comparison: Comparison, how: "removed" | "added") =>
  linesOf(comparison).map(({ pieces }) => pieces.filter((piece) => piece.how !== (how === "removed" ? "added" : "removed")).map(({ text }) => text).join("")).filter(Boolean);

test("the sample shows each case of the reader", async () => {
  const api = newApi();
  const histories = await Promise.all(versionedArticles.map(async ({ id }) => (await api.openArticle(id, true)).history));
  expect(histories.map(({ count, waiting }) => [count, waiting?.why ?? null])).toEqual([[4, null], [2, "saved"], [2, "short"], [2, null]]);
  expect((await api.saved(null)).items.map(({ id }) => id)).toEqual(["versions-saved"]);
});

test("an article with one text has no history", async () => {
  const api = createSampleApi();
  expect((await api.openArticle("en-1", true)).history).toEqual({ count: 0, updatedAt: null, compareWith: null, waiting: null });
  expect(await api.articleVersions("en-1")).toEqual([]);
});

test("four versions, the newest first, and the last one that was read to compare with", async () => {
  const api = newApi();
  const { history, version } = await api.openArticle("versions-four", true);
  expect(version).toBeNull();
  expect(history.compareWith).toBe("four-3");
  const versions = await api.articleVersions("versions-four");
  expect(versions.map(({ id }) => id)).toEqual([null, "four-3", "four-2", "four-1"]);
  expect(versions[0]).toMatchObject({ isNewest: true, isFirst: false, isRead: true });
  expect(versions[3]).toMatchObject({ isNewest: false, isFirst: true, isRead: true });
});

test("an old version has its own text, links and pictures, and is read then", async () => {
  const api = newApi();
  const old = await api.openVersion("versions-four", "four-2");
  expect(old).toMatchObject({ id: "versions-four", version: "four-2", title: "Harbour light to close", episode: null, media: [], history: { count: 0 } });
  expect(old.images).toEqual(["https://images.example/light-old.png"]);
  await api.openLink("versions-four", 0, old.links[0]!, "four-2");
  await expect(api.openLink("versions-four", 0, old.links[0]!)).rejects.toBe("not_found");
  const versions = await api.articleVersions("versions-four");
  expect(versions.find(({ id }) => id === "four-2")!.isRead).toBe(true);
  expect(versions[0]!.isRead).toBe(false);
});

test("a version of another article, or the shown one, is not found", async () => {
  const api = newApi();
  for (const version of ["saved-2", "four-4", ""]) {
    await expect(api.openVersion("versions-four", version)).rejects.toBe("not_found");
    await expect(api.compareVersions("versions-four", version, null)).rejects.toBe("not_found");
  }
  await expect(api.articleVersions("nothing")).rejects.toBe("not_found");
});

test("a comparison has the words of both texts, and what words do not show", async () => {
  const api = newApi();
  const comparison = await api.compareVersions("versions-four", "four-1", null);
  expect(comparison).toMatchObject({ hasChangedWords: true });
  expect(linesOf(comparison)[0]).toEqual({
    kind: "title", other: null, pieces: [{ how: "same", text: "Harbour light" }, { how: "removed", text: " to close" }, { how: "added", text: " stays open" }],
  });
  expect(side(comparison, "removed")).toContain("The council will close the light on 1 March. It would cost 40,000 to repair the roof.");
  expect(side(comparison, "added")).toContain("The council will not close the light. It would cost 45,000 to repair the roof, and a donor pays half.");
  expect(linesOf(comparison).flatMap(({ other }) => other ?? [])).toEqual(["link_site", "indent"]);
  expect(linesOf(comparison).filter(({ pieces }) => pieces.every(({ how }) => how === "same")).length).toBeGreaterThan(5);
});

test("a text and itself have the same words", async () => {
  expect(await newApi().compareVersions("versions-four", null, null)).toMatchObject({ type: "lines", hasChangedWords: false });
});

test("two texts with too little in common are not compared", async () => {
  expect(await newApi().compareVersions("versions-other", "other-1", null)).toEqual({ type: "too_different" });
});

test("the newest text takes the place of a saved one, which stays as a version", async () => {
  const api = newApi();
  const before = await api.openArticle("versions-saved", true);
  await api.showNewest("versions-saved");
  await api.showNewest("versions-saved");
  const after = await api.openArticle("versions-saved", false);
  expect(after.blocks).not.toEqual(before.blocks);
  expect(after).toMatchObject({ saved: true, history: { count: 2, waiting: null, compareWith: "saved-1" } });
  expect(await api.articleVersions("versions-saved")).toMatchObject([{ id: null, isSaved: true, isNewest: true }, { id: "saved-1", isSaved: true, isNewest: false }]);
});

test("an article that is no longer saved shows its newest text, unless that was cut", async () => {
  const api = newApi();
  await api.setSaved("versions-saved", false);
  expect((await api.openArticle("versions-saved", false)).history.waiting).toBeNull();
  await api.setSaved("versions-cut", true);
  await api.setSaved("versions-cut", false);
  expect((await api.openArticle("versions-cut", false)).history.waiting).toMatchObject({ id: "cut-2", why: "short" });
});

test("the version that was opened last is what an article is compared with", async () => {
  const api = createSampleApi(versionedArticles);
  for (const version of ["four-1", "four-2", "four-1"]) {
    await api.openVersion("versions-four", version);
    expect((await api.openArticle("versions-four", false)).history.compareWith).toBe(version);
  }
});
