import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Api, Card, FeedInfo, Home } from "../api";
import { useApi } from "../api/context";

export type View = "home" | "saved";

type Loaded = { view: View; lists: Home; feeds: FeedInfo[] | null };
/** What the user did to an article. It wins over a list that was requested before. */
type Change = { read?: boolean; saved?: boolean; done?: boolean };

async function loadPage(api: Api, view: View, cursor: string | null): Promise<Home> {
  if (view === "home") return api.home(cursor);
  const { items, next } = await api.saved(cursor);
  return { priority: [], rest: items, next, canShowMore: false };
}

/** Adds a page. An item can come twice when the list changed between two pages. */
function append(lists: Home, page: Home): Home {
  const known = new Set([...lists.priority, ...lists.rest].map(({ id }) => id));
  return { ...lists, rest: [...lists.rest, ...page.rest.filter(({ id }) => !known.has(id))], next: page.next };
}

/** The articles of one list, with the user's changes shown before they are stored. */
export function useArticles(view: View) {
  const api = useApi();
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [failed, setFailed] = useState<View | null>(null);
  const [more, setMore] = useState<"idle" | "loading" | "failed">("idle");
  const [changes, setChanges] = useState<ReadonlyMap<string, Change>>(new Map());
  /** Only the newest request may replace the list. */
  const newest = useRef(0);
  /** How many articles to load again, so that the list does not shrink under the reader. */
  const shown = useRef(0);

  const load = useCallback(
    async (first: () => Promise<Home> = () => loadPage(api, view, null)) => {
      const request = ++newest.current;
      const wanted = shown.current;
      try {
        const [start, feeds] = await Promise.all([first(), api.feeds().catch(() => null)]);
        let lists = start;
        while (lists.next && lists.rest.length < wanted) {
          lists = append(lists, await loadPage(api, view, lists.next));
          if (request !== newest.current) return;
        }
        if (request !== newest.current) return;
        shown.current = lists.rest.length;
        setLoaded({ view, lists, feeds });
        setFailed(null);
        setMore("idle");
      } catch {
        if (request === newest.current) setFailed(view);
      }
    },
    [api, view],
  );

  useEffect(() => {
    shown.current = 0;
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load]);

  const current = loaded?.view === view ? loaded : null;

  const { priority, rest } = useMemo(() => {
    const show = (cards: Card[] = []) =>
      cards.flatMap((card) => {
        const change = changes.get(card.id);
        if (!change) return [card];
        if (change.done && view === "home") return [];
        return [{ ...card, read: change.read ?? card.read, saved: change.saved ?? card.saved }];
      });
    return { priority: show(current?.lists.priority), rest: show(current?.lists.rest) };
  }, [current, changes, view]);

  const change = (id: string, key: keyof Change, value: boolean) =>
    setChanges((all) =>
      all.get(id)?.[key] === value ? all : new Map(all).set(id, { ...all.get(id), [key]: value }),
    );

  async function store(id: string, key: keyof Change, value: boolean, write: Promise<void>) {
    change(id, key, value);
    try {
      await write;
    } catch (error) {
      change(id, key, !value);
      throw error;
    }
  }

  async function loadMore() {
    const cursor = current?.lists.next;
    if (!cursor || more === "loading") return;
    const request = newest.current;
    setMore("loading");
    try {
      const page = await loadPage(api, view, cursor);
      // A newer list has its own pages.
      if (request !== newest.current) return;
      const lists = append(current.lists, page);
      shown.current = lists.rest.length;
      setLoaded({ ...current, lists });
      setMore("idle");
    } catch {
      if (request === newest.current) setMore("failed");
    }
  }

  return {
    view,
    status: current ? ("ready" as const) : failed === view ? ("failed" as const) : ("loading" as const),
    priority,
    rest,
    /** Null when they could not be loaded. */
    feeds: current?.feeds ?? null,
    canShowMore: current?.lists.canShowMore ?? false,
    hasNext: Boolean(current?.lists.next),
    more,
    loadMore,
    reload: () => {
      setFailed(null);
      return load();
    },
    showMore: () => load(() => api.morePriority()),
    markRead: (id: string) => change(id, "read", true),
    /** Rejects when it is not stored, after taking the change back. */
    setSaved: (id: string, saved: boolean) => store(id, "saved", saved, api.setSaved(id, saved)),
    setDone: async (id: string, done: boolean) => {
      await store(id, "done", done, api.setDone(id, done));
      // The list may have been loaded again without it.
      if (!done) await load();
    },
  };
}

export type Articles = ReturnType<typeof useArticles>;
