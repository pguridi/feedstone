import { useMemo, useState } from "react";
import type { TreeNode } from "../api";
import { useApi } from "../api/context";
import { useStored } from "../hooks/useStored";
import { folderIds, isUnmade, unmadeId, withFolder, withMove, withName, withoutFolder, withoutNode } from "./nodes";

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
 * shows them. Every change rejects when it is not stored. `closedAtStart` are the
 * folders that were closed when the app ended, and `onClosed` keeps them for the next start.
 */
export function useTree(onStored: () => void, closedAtStart: string[] = [], onClosed?: (ids: string[]) => void) {
  const api = useApi();
  const { value: tree, failed, load, run } = useStored(api.folders, keepSame, onStored);
  /** The folders that the user closed, everywhere in the window. */
  const [closed, setClosed] = useState<ReadonlySet<string>>(() => new Set(closedAtStart));
  /** The folder that the user made last, and where. */
  const [made, setMade] = useState<{ id: string; parent: string | null } | null>(null);

  const close = (all: ReadonlySet<string>) => {
    setClosed(all);
    onClosed?.(folderIds(tree ?? []).filter((id) => all.has(id)));
  };
  const setOpen = (id: string, isOpen: boolean) => {
    const next = new Set(closed);
    if (isOpen) next.delete(id);
    else next.add(id);
    close(next);
  };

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
    setAllOpen: (isOpen: boolean) => close(new Set(isOpen ? [] : folderIds(tree ?? []))),
    /** At the top level it comes first, so that it can be seen from where it is asked for. */
    create: async (parent: string | null, name: string) => {
      let id = unmadeId();
      const before = parent === null ? (tree?.find((node) => !isUnmade(node.id))?.id ?? null) : null;
      const known = new Set(folderIds(tree ?? []));
      if (parent !== null && closed.has(parent)) setOpen(parent, true);
      await run(
        (nodes) => withFolder(nodes, { parent, before }, { type: "folder", id, name, children: [] }, known),
        async () => {
          id = await api.createFolder(parent, name);
          // It is there, whatever happens to its place.
          if (before !== null) await api.moveNode(id, parent, before).catch(() => {});
        },
      );
      setMade({ id, parent });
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
