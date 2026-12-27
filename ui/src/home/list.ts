import { useMemo } from "react";
import type { Card, FeedInfo } from "../api";
import type { Articles } from "./useArticles";

export type Section = { id: "priority" | "everything_else" | "saved"; cards: Card[] };

/** Why there is nothing to show. */
export type Empty = "no_feeds" | "offline" | "feeds_failing" | "no_articles" | "nothing_saved";

/** The articles as a layout shows them. */
export type ListData = Pick<Articles, "view" | "status" | "canShowMore" | "hasNext" | "more" | "loadMore" | "reload"> & {
  sections: Section[];
  empty: Empty | null;
  /** What Priority says when it has no articles. */
  priorityNote: "no_important_feeds" | "caught_up";
};

function whyEmpty(feeds: FeedInfo[] | null): Empty {
  if (!feeds) return "no_articles";
  if (feeds.length === 0) return "no_feeds";
  if (feeds.every(({ lastError }) => lastError === "network")) return "offline";
  if (feeds.every(({ lastError }) => lastError !== null)) return "feeds_failing";
  return "no_articles";
}

export function useListData(articles: Articles): ListData {
  const { view, status, priority, rest, feeds, canShowMore, hasNext, more, loadMore, reload } = articles;
  const isEmpty = status === "ready" && priority.length + rest.length === 0 && !hasNext && !canShowMore;
  const isShown = status === "ready" && !isEmpty;
  // Stays the same while only the selection moves, so that a list does not lay out every row again.
  const sections = useMemo((): Section[] => {
    if (!isShown) return [];
    if (view === "saved") return [{ id: "saved", cards: rest }];
    const picks: Section = { id: "priority", cards: priority };
    return rest.length > 0 || hasNext ? [picks, { id: "everything_else", cards: rest }] : [picks];
  }, [isShown, view, priority, rest, hasNext]);
  return {
    view, status, canShowMore, hasNext, more, loadMore, reload,
    sections,
    empty: !isEmpty ? null : view === "saved" ? "nothing_saved" : whyEmpty(feeds),
    priorityNote: feeds && !feeds.some(({ important }) => important) ? "no_important_feeds" : "caught_up",
  };
}
