import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Api, Card, FeedInfo, Home } from "../api";
import { useApi } from "../api/context";

export type View = "home" | "saved";

/** What is known about one list. It stays while another one is shown, so that coming back is quick. */
type State = { lists: Home | null; failed: boolean; more: "idle" | "loading" | "failed" };
const empty: State = { lists: null, failed: false, more: "idle" };

/** What the user did to an article. It wins over a list that was requested before. */
type Change = { read?: boolean; saved?: boolean; done?: boolean };
type Stored = "saved" | "done";
/** The changes to one article. They are sent in turn, so that the last one wins in the store too. */
type Writes = {
  last: Promise<unknown>;
  newest: { [key in Stored]?: Promise<void> };
  stored: { [key in Stored]?: boolean };
};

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

/** An article as the user left it. */
const withChange = (card: Card, change?: Change): Card =>
  change ? { ...card, read: change.read ?? card.read, saved: change.saved ?? card.saved } : card;

/** The articles of one list, with the user's changes shown before they are stored. */
export function useArticles(view: View) {
  const api = useApi();
  const [states, setStates] = useState<Record<View, State>>({ home: empty, saved: empty });
  const [feeds, setFeeds] = useState<FeedInfo[] | null>(null);
  const [changes, setChanges] = useState<ReadonlyMap<string, Change>>(new Map());
  const writes = useRef(new Map<string, Writes>());
  /** Only the newest request for a list may replace it. */
  const newest = useRef({ home: 0, saved: 0 });
  /** How many articles to load again, so that a list does not shrink under the reader. */
  const shown = useRef({ home: 0, saved: 0 });
  /** The list on the screen, for work that ends after it changed. */
  const visible = useRef(view);

  const patch = useCallback(
    (of: View, values: Partial<State>) => setStates((all) => ({ ...all, [of]: { ...all[of], ...values } })),
    [],
  );

  /** Replaces a list, starting with the page that `first` gives. Rejects only when it is the newest request. */
  const replace = useCallback(
    async (of: View, first: Promise<Home>) => {
      const request = ++newest.current[of];
      const wanted = shown.current[of];
      try {
        const [start, nextFeeds] = await Promise.all([first, api.feeds().catch(() => null)]);
        let lists = start;
        while (request === newest.current[of] && lists.next && lists.rest.length < wanted) {
          lists = append(lists, await loadPage(api, of, lists.next));
        }
        if (request !== newest.current[of]) return;
        shown.current[of] = lists.rest.length;
        setFeeds(nextFeeds);
        patch(of, { lists, failed: false, more: "idle" });
      } catch (error) {
        if (request !== newest.current[of]) return;
        // A page that was loading was dropped for this request.
        patch(of, { more: "idle" });
        throw error;
      }
    },
    [api, patch],
  );

  const load = useCallback(async () => {
    const of = visible.current;
    await replace(of, loadPage(api, of, null)).catch(() => patch(of, { failed: true }));
  }, [api, patch, replace]);

  useEffect(() => {
    visible.current = view;
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load, view]);

  const { lists, failed, more } = states[view];

  const { priority, rest } = useMemo(() => {
    const show = (cards: Card[] = []) =>
      cards.flatMap((card) => {
        const change = changes.get(card.id);
        if (!change) return [card];
        if (change.done && view === "home") return [];
        return [withChange(card, change)];
      });
    return { priority: show(lists?.priority), rest: show(lists?.rest) };
  }, [lists, changes, view]);

  const change = (id: string, key: keyof Change, value: boolean | undefined) =>
    setChanges((all) =>
      all.get(id)?.[key] === value ? all : new Map(all).set(id, { ...all.get(id), [key]: value }),
    );

  /** Shows a change and stores it. When that fails, it shows what is stored and rejects. */
  async function store(id: string, key: Stored, value: boolean, write: () => Promise<void>) {
    change(id, key, value);
    let article = writes.current.get(id);
    if (!article) writes.current.set(id, (article = { last: Promise.resolve(), newest: {}, stored: {} }));
    const turn = article.last.then(write);
    article.last = turn.catch(() => {});
    article.newest[key] = turn;
    try {
      await turn;
      article.stored[key] = value;
    } catch (error) {
      // A later change is still on its way. Without a stored one, the list has the answer.
      if (article.newest[key] === turn) change(id, key, article.stored[key]);
      throw error;
    }
  }

  async function loadMore() {
    const cursor = lists?.next;
    if (!cursor || more === "loading") return;
    const request = newest.current[view];
    patch(view, { more: "loading" });
    try {
      const page = await loadPage(api, view, cursor);
      // A newer list has its own pages.
      if (request !== newest.current[view]) return;
      const longer = append(lists, page);
      shown.current[view] = longer.rest.length;
      patch(view, { lists: longer, more: "idle" });
    } catch {
      if (request === newest.current[view]) patch(view, { more: "failed" });
    }
  }

  // Undo and refresh call these long after the render they come from. `reload` and `setDone` load
  // the list that is on the screen by then.
  return {
    view,
    status: lists ? ("ready" as const) : failed ? ("failed" as const) : ("loading" as const),
    priority,
    rest,
    /** Null when they could not be loaded. */
    feeds,
    canShowMore: lists?.canShowMore ?? false,
    hasNext: Boolean(lists?.next),
    more,
    loadMore,
    reload: () => {
      patch(visible.current, { failed: false });
      return load();
    },
    /** Rejects when they could not be loaded. */
    showMore: () => replace("home", api.morePriority()),
    /** An article that is no longer in the list, with the user's changes. */
    refreshed: (card: Card) => withChange(card, changes.get(card.id)),
    markRead: (id: string) => change(id, "read", true),
    /** Rejects when it is not stored. */
    setSaved: (id: string, saved: boolean) => store(id, "saved", saved, () => api.setSaved(id, saved)),
    setDone: async (id: string, done: boolean) => {
      await store(id, "done", done, () => api.setDone(id, done));
      // The list may have been loaded again without it.
      if (!done) await load();
    },
  };
}

export type Articles = ReturnType<typeof useArticles>;
