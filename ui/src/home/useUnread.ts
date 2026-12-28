import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { Unread } from "../api";
import { useApi } from "../api/context";
import type { FeedsInFolders } from "../folders/useTree";
import { type Change, type Changes, isUnread } from "./useArticles";

/** The store is asked at most this often. */
const GAP = 5000;
/** The same while feeds wait for their first check, as after "Start": then the counts follow the list. */
const SHORT_GAP = 1000;
/** Then at most one part of the time in so many goes into counting, which takes long in a large library. */
const SHARE = 20;

/** An answer of the store, with what the user had changed when it was asked. */
type Answer = { unread: Unread; changes: Changes };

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
  const asked = useRef(0);
  const gap = useRef(GAP);
  /** Only the newest request may replace the counts. */
  const newest = useRef(0);

  const ask = useCallback(() => {
    const request = ++newest.current;
    const changes = latest.current;
    const start = (asked.current = Date.now());
    api.unread().then(
      (unread) => {
        if (request !== newest.current) return;
        const short = Math.max(SHORT_GAP, (Date.now() - start) * SHARE);
        gap.current = unread.unchecked > 0 ? Math.min(short, GAP) : GAP;
        setAnswer({ unread, changes });
      },
      // The last counts stay.
      () => {},
    );
  }, [api]);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    /** Whether something changed that the next answer may not have yet. */
    let again = false;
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
      if (timer === undefined) askIn(Math.max(0, asked.current + gap.current - Date.now()));
    });
    onChange.current = () => {
      // Later, because the change is still on its way to the store.
      if (timer === undefined) askIn(GAP);
      else again = true;
    };
    return () => {
      clearTimeout(timer);
      onChange.current = () => {};
      stop();
    };
  }, [api, ask]);

  useEffect(() => {
    const before = latest.current;
    latest.current = changes;
    // Saving an article changes no count.
    if ([...changes].some(([id, change]) => shift(id, change, before) !== 0)) onChange.current();
  }, [changes]);

  const unread = useMemo(() => answer && withChanges(answer, changes, inFolders), [answer, changes, inFolders]);
  const reload = useCallback(() => {
    // What was changed may bring news soon, as new feeds do.
    gap.current = SHORT_GAP;
    ask();
  }, [ask]);
  return { unread, reload };
}

export const UnreadContext = createContext<Unread | null>(null);

/** How many articles are unread, in each feed and folder. The same counts for the whole window. */
export const useUnread = () => useContext(UnreadContext);
