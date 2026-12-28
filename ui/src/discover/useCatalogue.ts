import type { Catalogue } from "../api";
import { useApi } from "../api/context";
import { useStored } from "../hooks/useStored";

/** Stands for the ID of a feed that is being followed, until Rust has said it. */
const UNKNOWN = "";

/** Of a feed, only `followed` can change while the app runs. Gives back what stayed the same, so that little renders. */
function keepSame(old: Catalogue | null, next: Catalogue): Catalogue {
  if (!old) return next;
  const known = new Map(old.feeds.map((feed) => [feed.id, feed]));
  const feeds = next.feeds.map((feed) => {
    const before = known.get(feed.id);
    return before?.followed === feed.followed ? before : feed;
  });
  const isSame =
    old.feeds.length === feeds.length && feeds.every((feed, index) => feed === old.feeds[index]) &&
    JSON.stringify(old.suggestions) === JSON.stringify(next.suggestions);
  return isSame ? old : { ...next, feeds };
}

const withFollowed = (id: string, followed: string | null) => (all: Catalogue): Catalogue =>
  ({ ...all, feeds: all.feeds.map((feed) => (feed.id === id ? { ...feed, followed } : feed)) });

/**
 * The catalogue, with the user's changes shown before they are stored. It is loaded when the screen
 * opens. `onStored` loads everything else that shows feeds.
 */
export function useCatalogue(onStored: () => void) {
  const api = useApi();
  const { value: catalogue, failed, load, run } = useStored(api.catalogue, keepSame, onStored);
  const change = async (...args: Parameters<typeof run>) => {
    await run(...args);
    void load();
  };
  return {
    /** Null until it is known. */
    catalogue,
    failed,
    load,
    follow: (id: string) => change(withFollowed(id, UNKNOWN), async () => void (await api.followCatalogue([id]))),
    /** Answers with the ID for `restore`. */
    unfollow: async (id: string): Promise<string> => {
      let followed: string | null | undefined;
      await change(withFollowed(id, null), async () => {
        // Asked for here, because following it may have ended only now.
        followed = (await api.catalogue()).feeds.find((feed) => feed.id === id)?.followed;
        if (followed) await api.removeFeed(followed);
      });
      return followed ?? UNKNOWN;
    },
    restore: (id: string, followed: string) => change(withFollowed(id, followed), () => api.restoreFeed(followed)),
  };
}
