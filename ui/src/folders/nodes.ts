import type { TFunction } from "i18next";
import type { FeedInfo, TreeNode } from "../api";

/** As deep as the store lets folders be. */
export const MAX_LEVEL = 32;

type Folder = Extract<TreeNode, { type: "folder" }>;

/** One line of the tree. It holds plain values, so that a row can tell whether it changed. */
export type Row = {
  /** The ID of the folder, or of the place of the feed. */
  id: string;
  /** From 1. */
  level: number;
  /** Where it stands among its neighbours, from 0, and how many they are. */
  position: number;
  count: number;
  /** The folder it stands in. Null at the top level. */
  parent: string | null;
} & (
  | { type: "folder"; name: string; isOpen: boolean }
  | { type: "feed"; feed: FeedInfo; /** In how many folders the feed stands. */ places: number }
);

/** What to call a folder. */
export const folderTitle = (name: string, t: TFunction): string => name.trim() || t("folders.untitled");

/** Changes the nodes beside each other, in every folder. `parent` is null for the top level. */
function mapLevels(
  nodes: TreeNode[], change: (siblings: TreeNode[], parent: string | null) => TreeNode[], parent: string | null = null,
): TreeNode[] {
  return change(nodes, parent).map((node) =>
    node.type === "folder" ? { ...node, children: mapLevels(node.children, change, node.id) } : node);
}

function* walk(nodes: TreeNode[]): Generator<TreeNode> {
  for (const node of nodes) {
    yield node;
    if (node.type === "folder") yield* walk(node.children);
  }
}

export function findNode(nodes: TreeNode[], id: string): TreeNode | undefined {
  for (const node of walk(nodes)) if (node.id === id) return node;
  return undefined;
}

/** The nodes beside this one, and the folder that holds them. */
function neighbours(
  nodes: TreeNode[], id: string, parent: string | null = null,
): { siblings: TreeNode[]; index: number; parent: string | null } | null {
  const index = nodes.findIndex((node) => node.id === id);
  if (index >= 0) return { siblings: nodes, index, parent };
  for (const node of nodes) {
    const found = node.type === "folder" && neighbours(node.children, id, node.id);
    if (found) return found;
  }
  return null;
}

const holds = (nodes: TreeNode[], feedId: string) => nodes.some((node) => node.type === "feed" && node.feedId === feedId);

/**
 * The tree with exactly these feeds. A feed that was just added or removed can be in only one of
 * the two answers. One without a place stands at the end, by its own ID, as in the store.
 */
export function withFeeds(nodes: TreeNode[], feeds: FeedInfo[]): TreeNode[] {
  const missing = new Set(feeds.map(({ id }) => id));
  const present = new Set(missing);
  for (const node of walk(nodes)) if (node.type === "feed") missing.delete(node.feedId);
  const shown = mapLevels(nodes, (siblings) => siblings.filter((node) => node.type === "folder" || present.has(node.feedId)));
  return [...shown, ...[...missing].map((id): TreeNode => ({ type: "feed", id, feedId: id }))];
}

/** The lines that show: what is inside a closed folder does not. */
export function layOut(nodes: TreeNode[], feeds: FeedInfo[], closed: ReadonlySet<string>): Row[] {
  const known = new Map(feeds.map((feed) => [feed.id, feed]));
  const places = new Map<string, number>();
  for (const node of walk(nodes)) if (node.type === "feed") places.set(node.feedId, (places.get(node.feedId) ?? 0) + 1);
  const rows: Row[] = [];
  const add = (siblings: TreeNode[], parent: string | null, level: number) =>
    siblings.forEach((node, position) => {
      const place = { id: node.id, level, position, count: siblings.length, parent };
      if (node.type === "feed") {
        rows.push({ ...place, type: "feed", feed: known.get(node.feedId)!, places: places.get(node.feedId)! });
        return;
      }
      const isOpen = !closed.has(node.id);
      rows.push({ ...place, type: "folder", name: node.name, isOpen });
      if (isOpen) add(node.children, node.id, level + 1);
    });
  add(nodes, null, 1);
  return rows;
}

/** A place where a node can go. Null is the top level. `path` has the names of the folders down to it. */
export type Target = { id: string | null; path: string[] };

const heightOf = (node: TreeNode): number =>
  node.type === "feed" ? 0 : 1 + Math.max(0, ...node.children.map(heightOf));

/** Where a node can move to: not where it stands already, nor into itself, nor below the last level. */
export function targetsFor(nodes: TreeNode[], id: string): Target[] {
  const place = neighbours(nodes, id);
  if (!place) return [];
  const node = place.siblings[place.index]!;
  const height = heightOf(node);
  const fits = (parent: string | null, children: TreeNode[]) =>
    parent !== place.parent && !(node.type === "feed" && holds(children, node.feedId));
  const targets: Target[] = fits(null, nodes) ? [{ id: null, path: [] }] : [];
  const add = (siblings: TreeNode[], path: string[]) => {
    for (const other of siblings) {
      if (other.type === "feed" || other.id === id) continue;
      const inside = [...path, other.name];
      if (inside.length + height <= MAX_LEVEL && fits(other.id, other.children)) targets.push({ id: other.id, path: inside });
      add(other.children, inside);
    }
  };
  add(nodes, []);
  return targets;
}

/** Before which node to put this one, to move it up or down by one. Undefined at the end. */
export function stepTo(nodes: TreeNode[], id: string, by: 1 | -1): { parent: string | null; before: string | null } | undefined {
  const place = neighbours(nodes, id);
  if (!place?.siblings[place.index + by]) return undefined;
  const { siblings, index, parent } = place;
  return { parent, before: siblings[by === 1 ? index + 2 : index - 1]?.id ?? null };
}

// The changes as the store makes them, to show them before it did.

export const withFolder = (nodes: TreeNode[], parent: string | null, folder: Folder) =>
  mapLevels(nodes, (siblings, id) => (id === parent ? [...siblings, folder] : siblings));

export const withName = (nodes: TreeNode[], id: string, name: string) =>
  mapLevels(nodes, (siblings) => siblings.map((node) => (node.type === "folder" && node.id === id ? { ...node, name } : node)));

export const withoutNode = (nodes: TreeNode[], id: string) =>
  mapLevels(nodes, (siblings) => siblings.filter((node) => node.id !== id));

/** What it held takes its place. A feed that already stands there keeps only that place. */
export const withoutFolder = (nodes: TreeNode[], id: string) =>
  mapLevels(nodes, (siblings) =>
    siblings.flatMap((node) =>
      node.type === "folder" && node.id === id
        ? node.children.filter((child) => child.type === "folder" || !holds(siblings, child.feedId))
        : [node]));

export function withMove(nodes: TreeNode[], id: string, parent: string | null, before: string | null): TreeNode[] {
  // A feed without a place has the ID of the feed.
  const node = findNode(nodes, id) ?? { type: "feed", id, feedId: id };
  return mapLevels(withoutNode(nodes, id), (siblings, folder) => {
    if (folder !== parent || (node.type === "feed" && holds(siblings, node.feedId))) return siblings;
    const index = siblings.findIndex((other) => other.id === before);
    return siblings.toSpliced(index < 0 ? siblings.length : index, 0, node);
  });
}
