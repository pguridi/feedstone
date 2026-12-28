import { useMemo, useState } from "react";
import type { TreeNode } from "../api";
import { useApi } from "../api/context";
import { useStored } from "../hooks/useStored";
import { withFolder, withMove, withName, withoutFolder, withoutNode } from "./nodes";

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

/** Most changes are to articles, and then nobody has to render. */
const keepSame = (old: TreeNode[] | null, next: TreeNode[]) => (JSON.stringify(old) === JSON.stringify(next) ? old! : next);

/**
 * The folders, with the feeds in them, and the user's changes shown before they are stored. Called
 * once, in `Main`, for the whole window. `onStored` loads them again, with everything else that
 * shows them. Every change rejects when it is not stored.
 */
export function useTree(onStored: () => void) {
  const api = useApi();
  const { value: tree, failed, load, run } = useStored(api.folders, keepSame, onStored);
  /** The folders that the user closed, everywhere in the window and until the app ends. */
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
  /** The folder that the user made last, to show where it is. */
  const [made, setMade] = useState<string | null>(null);

  const setOpen = (id: string, isOpen: boolean) =>
    setClosed((all) => {
      const next = new Set(all);
      if (isOpen) next.delete(id);
      else next.add(id);
      return next;
    });

  /** Null until it is known. */
  const inFolders = useMemo(() => tree && feedsInFolders(tree), [tree]);
  return {
    /** Null until it is known. */
    tree,
    failed,
    inFolders,
    load,
    closed,
    setOpen,
    made,
    create: async (parent: string | null, name: string) => {
      // It has another ID until the store gives it one.
      let id = `new ${Date.now()}`;
      if (parent !== null) setOpen(parent, true);
      await run(
        (nodes) => withFolder(nodes, parent, { type: "folder", id, name, children: [] }),
        async () => {
          id = await api.createFolder(parent, name);
        },
      );
      setMade(id);
    },
    rename: (id: string, name: string) => run((nodes) => withName(nodes, id, name), () => api.renameFolder(id, name)),
    move: (id: string, parent: string | null, before: string | null) =>
      run((nodes) => withMove(nodes, id, parent, before), () => api.moveNode(id, parent, before)),
    removePlace: (id: string) => run((nodes) => withoutNode(nodes, id), () => api.removePlace(id)),
    remove: (id: string) => run((nodes) => withoutFolder(nodes, id), () => api.removeFolder(id)),
    restore: (id: string) => run((nodes) => nodes, () => api.restoreFolder(id)),
  };
}

export type Folders = ReturnType<typeof useTree>;

/** The name of a folder, or undefined when it is not there. */
export function folderName(nodes: TreeNode[], id: string): string | undefined {
  for (const node of nodes) {
    if (node.type === "feed") continue;
    const name = node.id === id ? node.name : folderName(node.children, id);
    if (name !== undefined) return name;
  }
  return undefined;
}
