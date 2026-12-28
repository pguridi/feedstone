import type { ErrorCode, TreeNode } from "./types";

type Folder = Extract<TreeNode, { type: "folder" }>;

const place = (id: string, feedId = id): TreeNode => ({ type: "feed", id, feedId });
const refuse = (code: ErrorCode): never => {
  throw code;
};

const sampleTree = (): TreeNode[] => [
  {
    type: "folder", id: "code", name: "Programming", children: [
      place("query"),
      place("lowlevel"),
      { type: "folder", id: "spanish", name: "En español", children: [place("cuaderno"), place("faro")] },
    ],
  },
  { type: "folder", id: "databases", name: "Databases", children: [place("query-2", "query")] },
];

/** The folders of the sample API. Its functions throw an `ErrorCode`. */
export function createSampleFolders() {
  let roots = sampleTree();
  let made = 0;
  /** The whole tree as it was before each removal. */
  const removed = new Map<string, TreeNode[]>();

  function find(id: string, siblings = roots): { siblings: TreeNode[]; index: number; node: TreeNode } | null {
    for (const [index, node] of siblings.entries()) {
      const found = node.id === id ? { siblings, index, node } : node.type === "folder" && find(id, node.children);
      if (found) return found;
    }
    return null;
  }
  const locate = (id: string) => find(id) ?? refuse("not_found");
  function folder(id: string): Folder {
    const { node } = locate(id);
    return node.type === "folder" ? node : refuse("not_found");
  }
  const childrenOf = (id: string | null) => (id === null ? roots : folder(id).children);
  const checked = (name: string) => name.trim() || refuse("not_allowed");
  const holds = (nodes: TreeNode[], feedId: string) => nodes.some((node) => node.type === "feed" && node.feedId === feedId);

  function feedsIn(nodes: TreeNode[]): string[] {
    return nodes.flatMap((node) => (node.type === "feed" ? [node.feedId] : feedsIn(node.children)));
  }

  /** A copy of the tree with only these feeds. */
  function only(nodes: TreeNode[], keeps: (feedId: string) => boolean): TreeNode[] {
    return nodes.flatMap((node): TreeNode[] => {
      if (node.type === "folder") return [{ ...node, children: only(node.children, keeps) }];
      return keeps(node.feedId) ? [{ ...node }] : [];
    });
  }

  return {
    /** The feeds without a place come last. A feed that is not `present` keeps its places. */
    list(present: string[]): TreeNode[] {
      const placed = feedsIn(roots);
      roots.push(...present.filter((id) => !placed.includes(id)).map((id) => place(id)));
      return only(roots, (id) => present.includes(id));
    },
    feedsOf: (id: string) => new Set(feedsIn(folder(id).children)),
    create(parent: string | null, name: string) {
      const siblings = childrenOf(parent);
      const id = `folder-${++made}`;
      siblings.push({ type: "folder", id, name: checked(name), children: [] });
      return id;
    },
    rename(id: string, name: string) {
      folder(id).name = checked(name);
    },
    move(id: string, parent: string | null, before: string | null) {
      const { siblings, index, node } = locate(id);
      const target = childrenOf(parent);
      if (node.type === "folder" && parent !== null && find(parent, [node])) refuse("not_allowed");
      if (before !== null && !target.some((other) => other.id === before)) refuse("not_found");
      if (before === id) return;
      siblings.splice(index, 1);
      // A feed stands once in each folder.
      if (node.type === "feed" && holds(target, node.feedId)) return;
      const end = before === null ? target.length : target.findIndex((other) => other.id === before);
      target.splice(end, 0, node);
    },
    /** Takes a feed out of all folders, so that it stands at the end of the top level. */
    forgetPlaces(feedId: string) {
      roots = only(roots, (id) => id !== feedId);
    },
    /** Gives a feed the places of another, which keeps them for when it comes back. */
    copyPlaces(from: string, to: string) {
      const copy = (nodes: TreeNode[]) => {
        for (const node of nodes) if (node.type === "folder") copy(node.children);
        const index = nodes.findIndex((node) => node.type === "feed" && node.feedId === from);
        if (index >= 0 && !holds(nodes, to)) nodes.splice(index + 1, 0, place(`place-${++made}`, to));
      };
      copy(roots);
    },
    removePlace(id: string) {
      const { siblings, index, node } = locate(id);
      if (node.type === "folder") return refuse("not_found");
      if (feedsIn(roots).filter((feedId) => feedId === node.feedId).length === 1) refuse("not_allowed");
      siblings.splice(index, 1);
    },
    removeFolder(id: string) {
      const { children } = folder(id);
      const { siblings, index } = locate(id);
      removed.set(id, structuredClone(roots));
      const moved = children.filter((node) => node.type === "folder" || !holds(siblings, node.feedId));
      siblings.splice(index, 1, ...moved);
    },
    /** Also takes back what changed since then, unlike the real one. */
    restoreFolder(id: string) {
      roots = removed.get(id) ?? refuse("not_found");
      removed.delete(id);
    },
  };
}
