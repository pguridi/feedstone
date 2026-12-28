import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Api, FeedInfo, Interval } from "../api";
import { useApi } from "../api/context";

/** What the user can choose for a feed. A name of `null` is the feed's own. */
export type FeedChange =
  | { important: boolean }
  | { private: boolean }
  | { fullPage: boolean }
  | { interval: Interval | null }
  | { name: string | null };

function store(api: Api, id: string, change: FeedChange): Promise<void> {
  if ("important" in change) return api.setFeedImportant(id, change.important);
  if ("private" in change) return api.setFeedPrivate(id, change.private);
  if ("fullPage" in change) return api.setFeedFullPage(id, change.fullPage);
  if ("interval" in change) return api.setFeedInterval(id, change.interval);
  return api.renameFeed(id, change.name);
}

const withChange = (feed: FeedInfo, change: FeedChange): FeedInfo =>
  "name" in change
    ? { ...feed, title: change.name ?? feed.ownTitle, named: change.name !== null }
    : { ...feed, ...change };

const isSame = (a: FeedInfo, b: FeedInfo) =>
  (Object.keys(b) as (keyof FeedInfo)[]).every((key) => a[key] === b[key]);

/** The new list, with the old object for each feed that did not change, so that its row does not render. The old list when nothing did. */
function keepSame(old: FeedInfo[] | null, next: FeedInfo[]): FeedInfo[] {
  const known = new Map(old?.map((feed) => [feed.id, feed]));
  const feeds = next.map((feed) => {
    const before = known.get(feed.id);
    return before && isSame(before, feed) ? before : feed;
  });
  return old?.length === feeds.length && feeds.every((feed, index) => feed === old[index]) ? old : feeds;
}

type Update = (feeds: FeedInfo[]) => FeedInfo[];

/**
 * The feeds, with the user's changes shown before they are stored. Called once, in `Main`, for the
 * whole window. `onStored` loads them again, with everything else that shows them.
 */
export function useFeeds(onStored: () => void) {
  const api = useApi();
  const [stored, setStored] = useState<FeedInfo[] | null>(null);
  /** The changes on their way. They show over any list that arrives meanwhile. */
  const [pending, setPending] = useState<Update[]>([]);
  const [failed, setFailed] = useState(false);
  /** Only the newest request may replace the list. */
  const newest = useRef(0);
  /** Changes are sent in turn, so that the last one wins in the store too. */
  const last = useRef<Promise<unknown>>(Promise.resolve());

  const load = useCallback(() => {
    const request = ++newest.current;
    return api.feeds().then(
      (next) => {
        if (request !== newest.current) return;
        setStored((old) => keepSame(old, next));
        setFailed(false);
      },
      () => {
        if (request === newest.current) setFailed(true);
      },
    );
  }, [api]);

  useEffect(() => {
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load]);

  /** Rejects when it is not stored, after taking the change back. */
  async function run(update: Update, write: () => Promise<void>) {
    setPending((all) => [...all, update]);
    const turn = last.current.then(write);
    last.current = turn.catch(() => {});
    try {
      await turn;
      setStored((all) => all && update(all));
      onStored();
    } catch (error) {
      void load();
      throw error;
    } finally {
      setPending((all) => all.filter((other) => other !== update));
    }
  }

  const feeds = useMemo(() => stored && pending.reduce((all, update) => update(all), stored), [stored, pending]);
  return {
    /** Null until they are loaded. */
    feeds,
    failed: failed && feeds === null,
    load,
    change: (id: string, change: FeedChange) =>
      run(
        (all) => all.map((feed) => (feed.id === id ? withChange(feed, change) : feed)),
        () => store(api, id, change),
      ),
    remove: (id: string) => run((all) => all.filter((feed) => feed.id !== id), () => api.removeFeed(id)),
    restore: (id: string) => run((all) => all, () => api.restoreFeed(id)),
  };
}

export type Feeds = ReturnType<typeof useFeeds>;
