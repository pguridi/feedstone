import { useMemo } from "react";
import type { Card, ErrorCode, FeedInfo } from "../api";
import type { Feeds } from "../feeds/useFeeds";
import type { Search } from "../search/useSearch";
import type { Articles, View } from "./useArticles";
import type { FeedsInFolders } from "../folders/useTree";

export type Section = { id: "priority" | "everything_else" | "saved" | "results" | "list"; cards: Card[] };

/** Why there is nothing to show. */
export type Empty =
  | "offline" | "feeds_failing" | "no_articles" | "nothing_saved" | "no_query" | "no_results"
  | "nothing_here" | "feed_failing" | "folder_failing";

/** The articles as a layout shows them. */
export type ListData = Pick<
  Articles, "view" | "key" | "status" | "canShowMore" | "hasNext" | "more" | "loadMore" | "look"
> & {
  /** Tries again what failed. */
  retry: () => Promise<unknown>;
  sections: Section[];
  /** The name of the folder or feed. Null for the other lists. */
  name: string | null;
  empty: Empty | null;
  /** Why the feed of this list fails, when `empty` is `feed_failing`. */
  failure: ErrorCode | null;
  /** What Priority says when it has no articles. */
  priorityNote: "no_important_feeds" | "no_picks_now" | "caught_up";
  /** Whether the user wants pictures beside the articles. */
  hasPictures: boolean;
  /** What `CheckProgress` counts to above this list. Null for all but Home. */
  checkTotal: number | null;
  /** The field above the results. Null for the other lists. */
  search: (Pick<Search, "text" | "type" | "submit"> & Pick<Articles, "isSearching" | "isIndexing" | "hasNext"> & {
    /** Whether it had only empty pages so far, and goes on. */
    isStillSearching: boolean;
    /** How many articles are there for what is typed. Null until that is known. */
    found: number | null;
  }) | null;
};

const failureOf = (view: View, feeds: FeedInfo[] | null) =>
  (typeof view === "object" && view.type === "feed" && feeds?.find(({ id }) => id === view.id)?.lastError) || null;

/** What keeps all of these feeds from bringing articles, if anything does. */
function whyAllFail(feeds: FeedInfo[]): "offline" | "feeds_failing" | null {
  if (feeds.length === 0 || feeds.some(({ lastError }) => lastError === null)) return null;
  return feeds.every(({ lastError }) => lastError === "network") ? "offline" : "feeds_failing";
}

function whyEmpty(
  view: View, feeds: FeedInfo[] | null, inFolders: FeedsInFolders | null, query: string, failure: ErrorCode | null,
): Empty {
  const all = feeds ?? [];
  if (view === "home") return whyAllFail(all) ?? "no_articles";
  if (view === "saved") return "nothing_saved";
  if (view === "search") return query ? "no_results" : "no_query";
  if (view.type === "feed") return failure ? "feed_failing" : "nothing_here";
  const inside = inFolders?.get(view.id);
  const why = whyAllFail(all.filter(({ id }) => inside?.has(id)));
  return why === "feeds_failing" ? "folder_failing" : (why ?? "nothing_here");
}

export function useListData(
  /** Its `reload` loads the feeds and folders too, because Home says other things without them. */
  articles: Omit<Articles, "reload"> & { reload: () => Promise<unknown> },
  search: Search,
  name: string | null,
  { feeds, failed: haveFeedsFailed }: Pick<Feeds, "feeds" | "failed">,
  inFolders: FeedsInFolders | null,
  checkTotal: number,
  /** Whether the user chose any. */
  hasTopics: boolean,
): Omit<ListData, "hasPictures"> {
  const {
    view, key, priority, rest, canShowMore, hasNext, more, loadMore, look, reload, isSearching, isUndecided, isIndexing,
  } = articles;
  // The feeds tell why a list is empty, and what to say above it.
  const needsFeeds = view === "home" || typeof view === "object";
  const isStuck = isUndecided && more === "failed";
  const status = isStuck
    ? "failed"
    : needsFeeds && articles.status === "ready" && !feeds && !haveFeedsFailed ? "loading" : articles.status;
  // What was looked through already stays.
  const retry = isStuck ? loadMore : reload;
  const isEmpty = status === "ready" && priority.length + rest.length === 0 && !hasNext && !canShowMore;
  const isShown = status === "ready" && !isEmpty && !isUndecided;
  // Stays the same while only the selection moves, so that a list does not lay out every row again.
  const sections = useMemo((): Section[] => {
    if (!isShown) return [];
    if (view !== "home") {
      return [{ id: typeof view === "object" ? "list" : view === "search" ? "results" : view, cards: rest }];
    }
    const picks: Section = { id: "priority", cards: priority };
    return rest.length > 0 || hasNext ? [picks, { id: "everything_else", cards: rest }] : [picks];
  }, [isShown, view, priority, rest, hasNext]);
  const { text, query, type } = search;
  const failure = failureOf(view, feeds);
  const submit = () => {
    search.submit();
    // The same words would not be searched again.
    if (status === "failed" && text.trim() === query) void retry();
  };
  return {
    view, key, status, canShowMore, hasNext, more, loadMore, look, retry,
    sections,
    name,
    empty: isEmpty ? whyEmpty(view, feeds, inFolders, query, failure) : null,
    failure,
    // With topics nobody knows whether there were picks today. On the first day all articles can be old.
    priorityNote: hasTopics ? "no_picks_now" : feeds && !feeds.some(({ important }) => important) ? "no_important_feeds" : "caught_up",
    checkTotal: view === "home" ? checkTotal : null,
    search: view === "search"
      ? {
          text, type, submit, isSearching, isIndexing, hasNext,
          isStillSearching: isUndecided && !isStuck,
          found: status === "ready" && query && !isSearching && !isUndecided && text.trim() === query ? rest.length : null,
        }
      : null,
  };
}
