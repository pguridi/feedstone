import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { FeedInfo } from "../api";
import { useApi } from "../api/context";

type Update = (feeds: FeedInfo[]) => FeedInfo[];

/** The feeds, with the user's changes shown before they are stored. */
export function useFeeds() {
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
        setStored(next);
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
  async function change(update: Update, write: () => Promise<void>) {
    setPending((all) => [...all, update]);
    const turn = last.current.then(write);
    last.current = turn.catch(() => {});
    try {
      await turn;
      setStored((all) => all && update(all));
    } finally {
      setPending((all) => all.filter((other) => other !== update));
      void load();
    }
  }

  const feeds = useMemo(() => stored && pending.reduce((all, update) => update(all), stored), [stored, pending]);
  return {
    /** Null until they are loaded. */
    feeds,
    failed: failed && feeds === null,
    load,
    setImportant: (id: string, important: boolean) =>
      change(
        (all) => all.map((feed) => (feed.id === id ? { ...feed, important } : feed)),
        () => api.setFeedImportant(id, important),
      ),
    remove: (id: string) => change((all) => all.filter((feed) => feed.id !== id), () => api.removeFeed(id)),
  };
}
