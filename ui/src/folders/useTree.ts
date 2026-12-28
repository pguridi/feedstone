import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { TreeNode } from "../api";
import { useApi } from "../api/context";

/** The IDs of the feeds in each folder and in those inside it. */
export type FeedsInFolders = ReadonlyMap<string, ReadonlySet<string>>;

function feedsInFolders(nodes: TreeNode[]): FeedsInFolders {
  const all = new Map<string, Set<string>>();
  const collect = (nodes: TreeNode[]): string[] =>
    nodes.flatMap((node) => {
      if (node.type === "feed") return [node.feedId];
      const feeds = collect(node.children);
      all.set(node.id, new Set(feeds));
      return feeds;
    });
  collect(nodes);
  return all;
}

/** The folders, with the feeds in them. Called once, in `Main`, for the whole window. */
export function useTree() {
  const api = useApi();
  /** Null until it is known. When it cannot be loaded, the last one stays. */
  const [tree, setTree] = useState<TreeNode[] | null>(null);
  /** Only the newest request may replace it. */
  const newest = useRef(0);

  const load = useCallback(() => {
    const request = ++newest.current;
    return api.folders().then(
      (next) => {
        // Most changes are to articles, and then nobody has to render.
        if (request === newest.current) setTree((old) => (JSON.stringify(old) === JSON.stringify(next) ? old : next));
      },
      () => {},
    );
  }, [api]);

  useEffect(() => {
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load]);

  /** Null until it is known. */
  const inFolders = useMemo(() => tree && feedsInFolders(tree), [tree]);
  return { tree, inFolders, load };
}

/** The name of a folder, or undefined when it is not there. */
export function folderName(nodes: TreeNode[], id: string): string | undefined {
  for (const node of nodes) {
    if (node.type === "feed") continue;
    const name = node.id === id ? node.name : folderName(node.children, id);
    if (name !== undefined) return name;
  }
  return undefined;
}
