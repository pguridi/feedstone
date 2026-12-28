import { useCallback, useEffect, useRef, useState } from "react";
import type { TreeNode } from "../api";
import { useApi } from "../api/context";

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
        if (request === newest.current) setTree(next);
      },
      () => {},
    );
  }, [api]);

  useEffect(() => {
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load]);

  return { tree, load };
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
