import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Api, Card, Home, ListId, Page } from "../api";
import { useApi } from "../api/context";

export type View = "home" | "saved" | "search" | ListId;

/** Where a list is kept. Only the last search is kept, and the last list of a folder or feed. */
type Slot = "home" | "saved" | "search" | "list";
type Loaded = Home & { indexing?: boolean };

/** What to ask for. The key tells apart what takes turns in one slot. */
type Source = { slot: Slot; key: string; page: (cursor: string | null) => Promise<Loaded> };

/** What is known about one list. It stays while another one is shown, so that coming back is quick. */
type State = {
  lists: Loaded | null;
  /** The keys of what `lists` answers and of what failed. */
  key: string | null;
  failed: string | null;
  /** What is no longer there. Opening it again makes another source, which may be there. */
  gone: Source | null;
  more: "idle" | "loading" | "failed";
  /** Whether `lists` is known to be wrong. It goes when it cannot be loaded again. */
  isStale: boolean;
};
const empty: State = { lists: null, key: null, failed: null, gone: null, more: "idle", isStale: false };
const nothing: Loaded = { priority: [], rest: [], next: null, canShowMore: false };

/** What the user did to an article, with the article as it was before. It wins over a list that was requested before. */
export type Change = { card: Card; read?: boolean; saved?: boolean; done?: boolean };
export type Changes = ReadonlyMap<string, Change>;
export const isUnread = ({ card, read, done }: Change) => !(read ?? card.read) && !done;

type Stored = "saved" | "done";
/** The changes to one article. They are sent in turn, so that the last one wins in the store too. */
type Writes = {
  last: Promise<unknown>;
  newest: { [key in Stored]?: Promise<void> };
  stored: { [key in Stored]?: boolean };
};

export const keyOf = (list: ListId) => `${list.type} ${list.id}`;

/** The pages of a list without Priority. */
const plain =
  (load: (cursor: string | null) => Promise<Page & { indexing?: boolean }>): Source["page"] =>
  async (cursor) => {
    const { items, ...page } = await load(cursor);
    return { ...nothing, ...page, rest: items };
  };

function sourceOf(api: Api, view: View, query: string): Source {
  if (view === "home") return { slot: view, key: view, page: (cursor) => api.home(cursor) };
  if (view === "saved") return { slot: view, key: view, page: plain((cursor) => api.saved(cursor)) };
  if (view === "search") {
    const page = plain(async (cursor) => (query ? api.search(query, cursor) : { items: [], next: null }));
    return { slot: view, key: `search ${query}`, page };
  }
  return { slot: "list", key: keyOf(view), page: plain((cursor) => api.articlesIn(view, cursor)) };
}

/** Adds a page. An item can come twice when the list changed between two pages. */
function append(lists: Loaded, page: Home): Loaded {
  const known = new Set([...lists.priority, ...lists.rest].map(({ id }) => id));
  return { ...lists, rest: [...lists.rest, ...page.rest.filter(({ id }) => !known.has(id))], next: page.next };
}

/** An article as the user left it. */
const withChange = (card: Card, change?: Change): Card =>
  change ? { ...card, read: change.read ?? card.read, saved: change.saved ?? card.saved } : card;

/**
 * The articles of one list, with the user's changes shown before they are stored. `query` is for
 * the search. Its last results stay until those of the next one are there.
 */
export function useArticles(view: View, query: string) {
  const api = useApi();
  const asked = view === "search" ? query : "";
  const source = useMemo(() => sourceOf(api, view, asked), [api, view, asked]);
  const { slot } = source;
  const [states, setStates] = useState<Record<Slot, State>>({ home: empty, saved: empty, search: empty, list: empty });
  const [changes, setChanges] = useState<Changes>(new Map());
  const writes = useRef(new Map<string, Writes>());
  /** Only the newest request for a list may replace it. A page belongs to the list of its number. */
  const newest = useRef<Record<Slot, number>>({ home: 0, saved: 0, search: 0, list: 0 });
  /** How many articles to load again, so that a list does not shrink under the reader. */
  const shown = useRef<{ [slot in Slot]?: { key: string; count: number } }>({});
  /** The list on the screen, for work that ends after it changed. */
  const visible = useRef(source);

  const patch = useCallback(
    (of: Slot, values: Partial<State>) => setStates((all) => ({ ...all, [of]: { ...all[of], ...values } })),
    [],
  );

  /** Replaces a list, starting with the page that `first` gives. Rejects only when it is the newest request. */
  const replace = useCallback(
    async ({ slot: of, key, page }: Source, first: Promise<Loaded>) => {
      const request = ++newest.current[of];
      // Asked each time, because a page can still arrive meanwhile.
      const wanted = () => (shown.current[of]?.key === key ? shown.current[of].count : 0);
      try {
        let lists = await first;
        while (request === newest.current[of] && lists.next && lists.rest.length < wanted()) {
          lists = append(lists, await page(lists.next));
        }
        if (request !== newest.current[of]) return;
        // A page that was asked for meanwhile belongs to the list that goes now.
        newest.current[of]++;
        shown.current[of] = { key, count: lists.rest.length };
        patch(of, { ...empty, lists, key });
      } catch (error) {
        if (request !== newest.current[of]) return;
        // A page that was loading before was dropped for this request, so all of them are.
        newest.current[of]++;
        patch(of, { more: "idle" });
        throw error;
      }
    },
    [patch],
  );

  const load = useCallback(async () => {
    const from = visible.current;
    await replace(from, from.page(null)).catch((error: unknown) => {
      const isGone = from.slot === "list" && error === "not_found";
      if (isGone) return patch(from.slot, { gone: from });
      setStates((all) => {
        const { isStale, ...state } = all[from.slot];
        return { ...all, [from.slot]: { ...(isStale ? empty : { ...state, isStale }), failed: from.key } };
      });
    });
  }, [patch, replace]);

  useEffect(() => {
    visible.current = source;
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load, source]);

  const state = states[slot];
  const { more } = state;
  const isOwn = state.key === source.key;
  const isBlank = view === "search" && !query;
  const hasFailed = !isOwn && !isBlank && state.failed === source.key;
  /** The results of the search before stay meanwhile. That it had none says nothing about this one. */
  const keepsLast = view === "search" && !hasFailed && Boolean(state.lists?.rest.length);
  const lists = isBlank ? nothing : isOwn || keepsLast ? state.lists : null;

  const { priority, rest } = useMemo(() => {
    const show = (cards: Card[] = []) =>
      cards.flatMap((card) => {
        const change = changes.get(card.id);
        if (!change) return [card];
        if (change.done && (slot === "home" || slot === "list")) return [];
        return [withChange(card, change)];
      });
    return { priority: show(lists?.priority), rest: show(lists?.rest) };
  }, [lists, changes, slot]);

  const change = (card: Card, key: "read" | Stored, value: boolean | undefined) =>
    setChanges((all) => {
      const before = all.get(card.id);
      return before?.[key] === value ? all : new Map(all).set(card.id, { card, ...before, [key]: value });
    });

  /** Shows a change and stores it. When that fails, it shows what is stored and rejects. */
  async function store(card: Card, key: Stored, value: boolean, write: () => Promise<void>) {
    const { id } = card;
    change(card, key, value);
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
      if (article.newest[key] === turn) change(card, key, article.stored[key]);
      throw error;
    }
  }

  async function loadMore() {
    const cursor = lists?.next;
    // The results of the search before are about to go.
    if (!cursor || !isOwn || more === "loading") return;
    const request = newest.current[slot];
    patch(slot, { more: "loading" });
    try {
      const page = await source.page(cursor);
      // A newer list has its own pages.
      if (request !== newest.current[slot]) return;
      const longer = append(lists, page);
      shown.current[slot] = { key: source.key, count: longer.rest.length };
      patch(slot, { lists: longer, more: "idle" });
    } catch {
      if (request === newest.current[slot]) patch(slot, { more: "failed" });
    }
  }

  // Undo and refresh call these long after the render they come from. `reload` and `setDone` load
  // the list that is on the screen by then.
  return {
    view,
    slot,
    /** Tells the articles that are shown now from those of another search or list. */
    key: (!isBlank && lists && state.key) || source.key,
    /** Whether the results are still those of the search before, or none. */
    isSearching: view === "search" && !isOwn && !isBlank && !hasFailed,
    /** Whether some articles cannot be found yet. */
    isIndexing: lists?.indexing ?? false,
    /** Whether the folder or feed is no longer there. */
    isGone: state.gone === source,
    /** What the user did in all lists. */
    changes,
    status: lists ? ("ready" as const) : hasFailed ? ("failed" as const) : ("loading" as const),
    priority,
    rest,
    canShowMore: lists?.canShowMore ?? false,
    hasNext: Boolean(lists?.next),
    more,
    loadMore,
    /** Never rejects. After `isStale`, no list stays as it is, not even when this fails. */
    reload: ({ isStale = false }: { isStale?: boolean } = {}) => {
      if (isStale) {
        setStates(({ home, saved, search, list }) => ({
          home: { ...home, isStale }, saved: { ...saved, isStale }, search: { ...search, isStale }, list: { ...list, isStale },
        }));
      }
      patch(visible.current.slot, { failed: null });
      return load();
    },
    /** Rejects when they could not be loaded. */
    showMore: () => replace(source, api.morePriority()),
    /** An article that is no longer in the list, with the user's changes. */
    refreshed: (card: Card) => withChange(card, changes.get(card.id)),
    markRead: (card: Card) => change(card, "read", true),
    /** Rejects when it is not stored. */
    setSaved: (card: Card, saved: boolean) => store(card, "saved", saved, () => api.setSaved(card.id, saved)),
    setDone: async (card: Card, done: boolean) => {
      await store(card, "done", done, () => api.setDone(card.id, done));
      // The list may have been loaded again without it.
      if (!done) await load();
    },
  };
}

export type Articles = ReturnType<typeof useArticles>;
