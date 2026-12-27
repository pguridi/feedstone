import { useCallback, useEffect, useRef, useState } from "react";
import type { FeedInfo } from "../api";
import { useApi } from "../api/context";

/** The feeds, with the user's changes shown before they are stored. */
export function useFeeds() {
  const api = useApi();
  const [feeds, setFeeds] = useState<FeedInfo[] | null>(null);
  const [failed, setFailed] = useState(false);
  /** Only the newest request may replace the list. A change makes earlier ones old. */
  const newest = useRef(0);

  const load = useCallback(async () => {
    const request = ++newest.current;
    try {
      const next = await api.feeds();
      if (request !== newest.current) return;
      setFeeds(next);
      setFailed(false);
    } catch {
      if (request === newest.current) setFailed(true);
    }
  }, [api]);

  useEffect(() => {
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load]);

  /** Rejects when it is not stored, after taking the change back. */
  async function change(update: (feeds: FeedInfo[]) => FeedInfo[], write: () => Promise<void>) {
    newest.current++;
    setFeeds((all) => all && update(all));
    try {
      await write();
    } catch (error) {
      setFeeds(feeds);
      throw error;
    } finally {
      void load();
    }
  }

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
