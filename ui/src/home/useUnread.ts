import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { TreeNode, Unread } from "../api";
import { useApi } from "../api/context";
import { type Change, type Changes, isUnread } from "./useArticles";

/** The store is asked at most this often. */
const GAP = 5000;

/** The IDs of the feeds in each folder and in those inside it. */
export type FeedsInFolders = ReadonlyMap<string, ReadonlySet<string>>;

/** An answer of the store, with what the user had changed when it was asked. */
type Answer = { unread: Unread; changes: Changes };

export function feedsInFolders(nodes: TreeNode[]): FeedsInFolders {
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

/** What a change adds to the number of unread articles since another state of the changes. */
const shift = (id: string, change: Change, before: Changes) =>
  Number(isUnread(change)) - Number(isUnread(before.get(id) ?? { card: change.card }));

/** The counts of the store, with what the user has changed since then. */
function withChanges({ unread, changes: before }: Answer, changes: Changes, inFolders: FeedsInFolders | null): Unread {
  const feeds = { ...unread.feeds };
  const folders = { ...unread.folders };
  const add = (counts: Record<string, number>, id: string, by: number) => {
    if (Object.hasOwn(counts, id)) counts[id] = Math.max(0, counts[id]! + by);
  };
  for (const [id, change] of changes) {
    const by = shift(id, change, before);
    if (by === 0) continue;
    for (const feed of change.card.feeds) add(feeds, feed, by);
    // A folder counts an article once, also when several of its feeds have it.
    for (const [folder, inside] of inFolders ?? []) {
      if (change.card.feeds.some((feed) => inside.has(feed))) add(folders, folder, by);
    }
  }
  return { ...unread, feeds, folders };
}

/**
 * Counts what is unread, for `UnreadContext`. Null until that is known: the counts matter less than
 * the rest. `reload` asks at once, for a change of many articles.
 */
export function useUnreadCounts(changes: Changes, inFolders: FeedsInFolders | null) {
  const api = useApi();
  const [answer, setAnswer] = useState<Answer | null>(null);
  const latest = useRef(changes);
  const onChange = useRef(() => {});
  const askNow = useRef(() => {});

  useEffect(() => {
    let asked = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    /** Whether something changed that the next answer may not have yet. */
    let again = false;
    /** Only the newest request may replace the counts. */
    let newest = 0;

    const ask = () => {
      const request = ++newest;
      const changes = latest.current;
      asked = Date.now();
      api.unread().then(
        (unread) => {
          if (request === newest) setAnswer({ unread, changes });
        },
        // The last counts stay.
        () => {},
      );
    };
    const askIn = (wait: number) => {
      timer = setTimeout(() => {
        timer = undefined;
        ask();
        if (again) askIn(GAP);
        again = false;
      }, wait);
    };

    ask();
    const stop = api.onArticlesChanged(() => {
      if (timer === undefined) askIn(Math.max(0, asked + GAP - Date.now()));
    });
    askNow.current = ask;
    onChange.current = () => {
      // Later, because the change is still on its way to the store.
      if (timer === undefined) askIn(GAP);
      else again = true;
    };
    return () => {
      newest = -1;
      clearTimeout(timer);
      onChange.current = () => {};
      askNow.current = () => {};
      stop();
    };
  }, [api]);

  useEffect(() => {
    const before = latest.current;
    latest.current = changes;
    // Saving an article changes no count.
    if ([...changes].some(([id, change]) => shift(id, change, before) !== 0)) onChange.current();
  }, [changes]);

  const unread = useMemo(() => answer && withChanges(answer, changes, inFolders), [answer, changes, inFolders]);
  return { unread, reload: useCallback(() => askNow.current(), []) };
}

export const UnreadContext = createContext<Unread | null>(null);

/** How many articles are unread, in each feed and folder. The same counts for the whole window. */
export const useUnread = () => useContext(UnreadContext);
