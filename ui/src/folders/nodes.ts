import type { TFunction } from "i18next";
import type { FeedInfo, TreeNode } from "../api";

/** As deep as the store lets folders be. */
export const MAX_LEVEL = 32;

/** The ID of a folder until the store gives it one. Nothing can be asked about it before that. */
const UNMADE = "new ";
export const unmadeId = () => `${UNMADE}${Date.now()}`;
export const isUnmade = (id: string) => id.startsWith(UNMADE);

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
  canMoveUp: boolean;
  canMoveDown: boolean;
  /** The folder it stands in. Null at the top level. */
  parent: string | null;
} & (
  | { type: "folder"; name: string; isOpen: boolean; isEmpty: boolean }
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

/** This node and those beside it, and the folder that holds them. None that is still being made. */
function neighbours(
  nodes: TreeNode[], id: string, parent: string | null = null,
): { siblings: TreeNode[]; index: number; parent: string | null } | null {
  const siblings = nodes.filter((node) => !isUnmade(node.id));
  const index = siblings.findIndex((node) => node.id === id);
  if (index >= 0) return { siblings, index, parent };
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

/** The tree with only these feeds, and the folders that hold one of them. */
export function withOnly(nodes: TreeNode[], only: ReadonlySet<string>): TreeNode[] {
  return nodes.flatMap((node): TreeNode[] => {
    if (node.type === "feed") return only.has(node.feedId) ? [node] : [];
    const children = withOnly(node.children, only);
    return children.length > 0 ? [{ ...node, children }] : [];
  });
}

/** The lines that show: what is inside a closed folder does not. */
export function layOut(nodes: TreeNode[], feeds: FeedInfo[], closed: ReadonlySet<string>): Row[] {
  const known = new Map(feeds.map((feed) => [feed.id, feed]));
  const places = new Map<string, number>();
  for (const node of walk(nodes)) if (node.type === "feed") places.set(node.feedId, (places.get(node.feedId) ?? 0) + 1);
  const rows: Row[] = [];
  const add = (siblings: TreeNode[], parent: string | null, level: number) => {
    const made = siblings.filter(({ id }) => !isUnmade(id));
    siblings.forEach((node, position) => {
      const place = {
        id: node.id, level, position, count: siblings.length, parent,
        canMoveUp: node !== made[0], canMoveDown: node !== made.at(-1),
      };
      if (node.type === "feed") {
        rows.push({ ...place, type: "feed", feed: known.get(node.feedId)!, places: places.get(node.feedId)! });
        return;
      }
      const isOpen = !closed.has(node.id);
      rows.push({ ...place, type: "folder", name: node.name, isOpen, isEmpty: node.children.length === 0 });
      if (isOpen) add(node.children, node.id, level + 1);
    });
  };
  add(nodes, null, 1);
  return rows;
}

/** The closed folders that hide such a node: for each one the outermost, which can be seen. */
export function hiding(nodes: TreeNode[], closed: ReadonlySet<string>, isIt: (node: TreeNode) => boolean): string[] {
  return nodes.flatMap((node) => {
    if (node.type === "feed") return [];
    if (!closed.has(node.id)) return hiding(node.children, closed, isIt);
    for (const inside of walk(node.children)) if (isIt(inside)) return [node.id];
    return [];
  });
}

export function folderIds(nodes: TreeNode[]): string[] {
  return [...walk(nodes)].filter(({ type }) => type === "folder").map(({ id }) => id);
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
      if (other.type === "feed" || other.id === id || isUnmade(other.id)) continue;
      const inside = [...path, other.name];
      if (inside.length + height <= MAX_LEVEL && fits(other.id, other.children)) targets.push({ id: other.id, path: inside });
      add(other.children, inside);
    }
  };
  add(nodes, []);
  return targets;
}

/** Where a node stands: in which folder, and before which node. Null is the top level, and the end. */
type Place = { parent: string | null; before: string | null };

export function placeOf(nodes: TreeNode[], id: string): Place | undefined {
  const place = neighbours(nodes, id);
  return place ? { parent: place.parent, before: place.siblings[place.index + 1]?.id ?? null } : undefined;
}

export type Step = 1 | -1 | "top";

/** Where to put this node, to move it up or down by one, or to the top. Undefined when it is there. */
export function stepTo(nodes: TreeNode[], id: string, by: Step): Place | undefined {
  const place = neighbours(nodes, id);
  if (!place) return undefined;
  const { siblings, index, parent } = place;
  const to = by === "top" ? 0 : index + by;
  if (to === index || !siblings[to]) return undefined;
  return { parent, before: siblings[by === 1 ? to + 1 : to]?.id ?? null };
}

// The changes as the store makes them, to show them before it did.

function put(siblings: TreeNode[], node: TreeNode, before: string | null): TreeNode[] {
  const index = siblings.findIndex((other) => other.id === before);
  return siblings.toSpliced(index < 0 ? siblings.length : index, 0, node);
}

/** The store may already have it, under the ID that it gave. It is not one of those that were `known`. */
export const withFolder = (nodes: TreeNode[], { parent, before }: Place, folder: Folder, known: ReadonlySet<string>) =>
  mapLevels(nodes, (siblings, id) => {
    if (id !== parent) return siblings;
    const isThere = siblings.some((node) => node.type === "folder" && node.name === folder.name && !known.has(node.id));
    return isThere ? siblings : put(siblings, folder, before);
  });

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
    return put(siblings, node, before);
  });
}
