import { useMemo } from "react";
import type { Card, ErrorCode, FeedInfo } from "../api";
import type { Search } from "../search/useSearch";
import type { Articles, View } from "./useArticles";

export type Section = { id: "priority" | "everything_else" | "saved" | "results" | "list"; cards: Card[] };

/** Why there is nothing to show. */
export type Empty =
  | "no_feeds" | "offline" | "feeds_failing" | "no_articles" | "nothing_saved" | "no_query" | "no_results"
  | "nothing_here" | "feed_failing";

/** The articles as a layout shows them. */
export type ListData = Pick<
  Articles, "view" | "key" | "status" | "canShowMore" | "hasNext" | "more" | "loadMore" | "reload"
> & {
  sections: Section[];
  /** The name of the folder or feed. Null for the other lists. */
  name: string | null;
  empty: Empty | null;
  /** Why the feed of this list fails, when `empty` is `feed_failing`. */
  failure: ErrorCode | null;
  /** What Priority says when it has no articles. */
  priorityNote: "no_important_feeds" | "caught_up";
  /** The field above the results. Null for the other lists. */
  search: (Pick<Search, "text" | "type" | "submit"> & Pick<Articles, "isSearching" | "isIndexing">) | null;
};

const failureOf = (view: View, feeds: FeedInfo[] | null) =>
  (typeof view === "object" && view.type === "feed" && feeds?.find(({ id }) => id === view.id)?.lastError) || null;

function whyHomeIsEmpty(feeds: FeedInfo[] | null): Empty {
  if (!feeds) return "no_articles";
  if (feeds.length === 0) return "no_feeds";
  if (feeds.every(({ lastError }) => lastError === "network")) return "offline";
  if (feeds.every(({ lastError }) => lastError !== null)) return "feeds_failing";
  return "no_articles";
}

function whyEmpty(view: View, feeds: FeedInfo[] | null, query: string, failure: ErrorCode | null): Empty {
  if (view === "home") return whyHomeIsEmpty(feeds);
  if (view === "saved") return "nothing_saved";
  if (view === "search") return query ? "no_results" : "no_query";
  return failure ? "feed_failing" : "nothing_here";
}

export function useListData(articles: Articles, search: Search, name: string | null): ListData {
  const {
    view, key, status, priority, rest, feeds, canShowMore, hasNext, more, loadMore, reload, isSearching, isIndexing,
  } = articles;
  const isEmpty = status === "ready" && priority.length + rest.length === 0 && !hasNext && !canShowMore;
  const isShown = status === "ready" && !isEmpty;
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
    if (status === "failed" && text.trim() === query) void reload();
  };
  return {
    view, key, status, canShowMore, hasNext, more, loadMore, reload,
    sections,
    name,
    empty: isEmpty ? whyEmpty(view, feeds, query, failure) : null,
    failure,
    priorityNote: feeds && !feeds.some(({ important }) => important) ? "no_important_feeds" : "caught_up",
    search: view === "search" ? { text, type, submit, isSearching, isIndexing } : null,
  };
}
