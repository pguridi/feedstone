import { useEffect } from "react";
import type { Api, FeedInfo, FeedTopic, Interval } from "../api";
import { useApi } from "../api/context";
import { useStored } from "../hooks/useStored";

/** What the user can choose for a feed. A name of `null` is the feed's own. */
export type FeedChange =
  | { important: boolean }
  | { private: boolean }
  | { fullPage: boolean }
  | { interval: Interval | null }
  | { topic: FeedTopic }
  | { name: string | null };

function store(api: Api, id: string, change: FeedChange): Promise<void> {
  if ("important" in change) return api.setFeedImportant(id, change.important);
  if ("private" in change) return api.setFeedPrivate(id, change.private);
  if ("fullPage" in change) return api.setFeedFullPage(id, change.fullPage);
  if ("interval" in change) return api.setFeedInterval(id, change.interval);
  if ("topic" in change) return api.setFeedTopic(id, change.topic);
  return api.renameFeed(id, change.name);
}

function withChange(feed: FeedInfo, change: FeedChange): FeedInfo {
  if ("name" in change) return { ...feed, title: change.name ?? feed.ownTitle, named: change.name !== null };
  if (!("topic" in change)) return { ...feed, ...change };
  const { topic } = change;
  // What the catalogue says is known only once it was stored.
  return { ...feed, topicChoice: topic, topics: topic.type === "topic" ? [topic.id] : [], lostTopics: false };
}

/** The new list, with the old object for each feed that did not change, so that its row does not render. The old list when nothing did. */
function keepSame(old: FeedInfo[] | null, next: FeedInfo[]): FeedInfo[] {
  const known = new Map(old?.map((feed) => [feed.id, feed]));
  const feeds = next.map((feed) => {
    const before = known.get(feed.id);
    return before && JSON.stringify(before) === JSON.stringify(feed) ? before : feed;
  });
  return old?.length === feeds.length && feeds.every((feed, index) => feed === old[index]) ? old : feeds;
}

/**
 * The feeds, with the user's changes shown before they are stored. Called once, in `Main`, for the
 * whole window. `onStored` loads them again, with everything else that shows them.
 * So does another `interval` of the app, because a feed says how often it is checked now.
 */
export function useFeeds(onStored: () => void, interval?: Interval) {
  const api = useApi();
  const { value: feeds, failed, load, run } = useStored(api.feeds, keepSame, onStored, interval);
  // They have new icons.
  useEffect(() => api.onPicturesChanged(() => void load()), [api, load]);
  return {
    /** Null until they are loaded. */
    feeds,
    failed,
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
