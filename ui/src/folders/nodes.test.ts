import { expect, test } from "vitest";
import type { TreeNode } from "../api";
import { sampleFeed } from "../api/sample-articles";
import { layOut, MAX_LEVEL, stepTo, targetsFor, withFeeds, withMove, withOnly, withoutFolder } from "./nodes";

const feed = (feedId: string, id = feedId): TreeNode => ({ type: "feed", id, feedId });
const folder = (id: string, ...children: TreeNode[]): TreeNode => ({ type: "folder", id, name: id.toUpperCase(), children });
/** The tree as text: `a b(c d)`. */
const draw = (nodes: TreeNode[]): string =>
  nodes.map((node) => (node.type === "feed" ? node.id : `${node.id}(${draw(node.children)})`)).join(" ");

const nodes = [feed("a"), folder("x", feed("b"), folder("y", feed("a", "a2"), feed("c"))), folder("z", feed("d"))];
const feeds = ["a", "b", "c", "d"].map((id) => sampleFeed(id, id));

test("the lines of the tree know their level, their neighbours and their folder", () => {
  const rows = layOut(nodes, feeds, new Set(["z"]));
  expect(rows.map(({ id, level, position, count, parent }) => [id, level, position, count, parent])).toEqual([
    ["a", 1, 0, 3, null], ["x", 1, 1, 3, null], ["b", 2, 0, 2, "x"], ["y", 2, 1, 2, "x"],
    ["a2", 3, 0, 2, "y"], ["c", 3, 1, 2, "y"], ["z", 1, 2, 3, null],
  ]);
  expect(rows.filter((row) => row.type === "feed").map((row) => row.places)).toEqual([2, 1, 2, 1]);
});

test("the tree has exactly the feeds that there are, and one without a place comes last", () => {
  expect(draw(withFeeds(nodes, [feeds[1]!, feeds[3]!, sampleFeed("new", "New")]))).toBe("x(b y()) z(d) new");
});

test("a feed can go to every folder but those where it stands, and a folder not into itself", () => {
  const ids = (id: string) => targetsFor(nodes, id).map((target) => target.id);
  expect(targetsFor(nodes, "b")).toEqual([
    { id: null, path: [] }, { id: "y", path: ["X", "Y"] }, { id: "z", path: ["Z"] },
  ]);
  // It stands at the top level already.
  expect(ids("a2")).toEqual(["x", "z"]);
  expect(ids("a")).toEqual(["x", "z"]);
  expect(ids("x")).toEqual(["z"]);
  expect(ids("y")).toEqual([null, "z"]);
  expect(ids("gone")).toEqual([]);
});

test("nothing goes below the last level", () => {
  let deep = folder(`l${MAX_LEVEL}`);
  for (let level = MAX_LEVEL - 1; level > 0; level--) deep = folder(`l${level}`, deep);
  const tree = [deep, folder("x", folder("y")), feed("a")];
  expect(targetsFor(tree, "a")).toHaveLength(MAX_LEVEL + 2);
  // It holds another one, so it needs two levels.
  expect(targetsFor(tree, "x").at(-1)!.id).toBe(`l${MAX_LEVEL - 2}`);
});

test("a step goes past one neighbour, and ends at the ends", () => {
  expect(stepTo(nodes, "x", -1)).toEqual({ parent: null, before: "a" });
  expect(stepTo(nodes, "a", 1)).toEqual({ parent: null, before: "z" });
  expect(stepTo(nodes, "b", 1)).toEqual({ parent: "x", before: null });
  expect(stepTo(nodes, "b", -1)).toBeUndefined();
  expect(stepTo(nodes, "z", 1)).toBeUndefined();
});

test("a move shows as the store makes it", () => {
  expect(draw(withMove(nodes, "z", null, "a"))).toBe("z(d) a x(b y(a2 c))");
  expect(draw(withMove(nodes, "y", "z", null))).toBe("a x(b) z(d y(a2 c))");
  // A feed stands once in each folder.
  expect(draw(withMove(nodes, "a2", null, null))).toBe("a x(b y(c)) z(d)");
  // One without a place gets one.
  expect(draw(withMove(nodes, "new", "z", "d"))).toBe("a x(b y(a2 c)) z(new d)");
});

test("what a removed folder held takes its place, and a feed that is there already keeps that one", () => {
  expect(draw(withoutFolder([feed("a"), folder("x", feed("a", "a2"), feed("b"), folder("y")), feed("c")], "x"))).toBe("a b y() c");
});

test("with only some feeds, folders without one of them are left out", () => {
  expect(draw(withOnly(nodes, new Set(["a", "d"])))).toBe("a x(y(a2)) z(d)");
  expect(draw(withOnly([folder("empty"), folder("x", folder("y", feed("b")))], new Set(["a"])))).toBe("");
});
