import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Api, Card, CardPictures, Home, ListId, Page } from "../api";
import { useApi } from "../api/context";
import { useStable } from "../hooks/useStable";

export type View = "home" | "saved" | "search" | ListId;

/** Where a list is kept. Only the last search is kept, and the last list of a folder or feed. */
type Slot = "home" | "saved" | "search" | "list";
type Loaded = Home & { indexing?: boolean; moment?: string | null };

/** What to ask for. The key tells apart what takes turns in one slot. */
type Source = { slot: Slot; key: string; isBehind?: boolean; page: (cursor: string | null) => Promise<Loaded> };

/** What is known about one list. It stays while another one is shown, so that coming back is quick. */
type State = {
  lists: Loaded | null;
  /** The keys of what `lists` answers and of what failed. */
  key: string | null;
  failed: string | null;
  /** What is no longer there. Opening it again makes another source, which may be there. */
  gone: Source | null;
  more: "idle" | "loading" | "failed";
};
const empty: State = { lists: null, key: null, failed: null, gone: null, more: "idle" };
const nothing: Loaded = { priority: [], rest: [], next: null, canShowMore: false };

/** What the user did to an article, with the article as it was before. It wins over a list that was requested before. */
export type Change = { card: Card; read?: boolean; saved?: boolean; done?: boolean };
export type Changes = ReadonlyMap<string, Change>;
export const isUnread = ({ card, read, done }: Change) => !(read ?? card.read) && !(done ?? card.done);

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
  (load: (cursor: string | null) => Promise<Page & Pick<Loaded, "indexing" | "moment">>): Source["page"] =>
  async (cursor) => {
    const { items, ...page } = await load(cursor);
    return { ...nothing, ...page, rest: items };
  };

function sourceOf(api: Api, view: View, query: string, isBehind: boolean): Source {
  if (view === "home") return { slot: view, key: view, isBehind, page: (cursor) => api.home(cursor, isBehind) };
  if (view === "saved") return { slot: view, key: view, page: plain((cursor) => api.saved(cursor)) };
  if (view === "search") {
    const page = plain(async (cursor) => (query ? api.search(query, cursor) : { items: [], next: null }));
    return { slot: view, key: `search ${query}`, page };
  }
  return { slot: "list", key: keyOf(view), page: plain((cursor) => api.articlesIn(view, cursor)) };
}

/** Adds a page. An item can come twice when the list changed between two pages. */
function append(lists: Loaded, page: Loaded): Loaded {
  const known = new Set([...lists.priority, ...lists.rest].map(({ id }) => id));
  return { ...lists, rest: [...lists.rest, ...page.rest.filter(({ id }) => !known.has(id))], next: page.next, indexing: page.indexing };
}

/**
 * Puts new icons and thumbnails into the cards that are there. The card of another site by now keeps its own.
 * What does not change stays the same object, so that nothing renders for it.
 */
function withPictures(lists: Loaded, pictures: CardPictures[]): Loaded {
  const known = new Map(pictures.map((shown) => [shown.id, shown]));
  const show = (cards: Card[]) => {
    const next = cards.map((card) => {
      const { site, icon, thumbnail } = known.get(card.id) ?? card;
      return site !== card.site || (icon === card.icon && thumbnail === card.thumbnail) ? card : { ...card, icon, thumbnail };
    });
    return next.some((card, index) => card !== cards[index]) ? next : cards;
  };
  const [priority, rest] = [show(lists.priority), show(lists.rest)];
  return priority === lists.priority && rest === lists.rest ? lists : { ...lists, priority, rest };
}

/** How many articles to load again. After an end without any, those that a later page may have now. */
const countOf = ({ rest, next }: Loaded) => (next ? rest.length : Math.max(1, rest.length));

/** An article as the user left it. */
const withChange = (card: Card, change?: Change): Card =>
  change ? { ...card, read: change.read ?? card.read, saved: change.saved ?? card.saved } : card;

/**
 * The articles of one list, with the user's changes shown before they are stored. `query` is for
 * the search. Its last results stay until those of the next one are there. `isBehind` is whether Home is not seen,
 * or not as it will be. It is loaded again when that ends.
 */
export function useArticles(view: View, query: string, isBehind: boolean) {
  const api = useApi();
  const asked = view === "search" ? query : "";
  const isCovered = view === "home" && isBehind;
  const source = useMemo(() => sourceOf(api, view, asked, isCovered), [api, view, asked, isCovered]);
  const { slot } = source;
  const [states, setStates] = useState<Record<Slot, State>>({ home: empty, saved: empty, search: empty, list: empty });
  const [changes, setChanges] = useState<Changes>(new Map());
  const writes = useRef(new Map<string, Writes>());
  /** Only the newest request for a list may replace it. A page belongs to the list of its number. */
  const newest = useRef<Record<Slot, number>>({ home: 0, saved: 0, search: 0, list: 0 });
  /**
   * How many articles to load again, so that a list does not shrink under the reader, and what the list
   * stands for. No `moment` when it could not be loaded again: it may be another one by now.
   */
  const shown = useRef<{ [slot in Slot]?: { key: string; count: number; moment: string | null } }>({});
  /** The lists that are known to be wrong. Each goes when it cannot be loaded again. */
  const stale = useRef(new Set<Slot>());
  /** Whether the search on the screen is asked for, from its first page on. */
  const isSearchLoading = useRef(false);
  /** The cards on the screen that lacked a thumbnail when the user began to look at them. */
  const inView = useRef<string[]>([]);
  /** How often Rust told of new pictures. What was asked for before the last time may lack them. */
  const told = useRef(0);
  /** Counts up when the cards on the screen may lack pictures. */
  const [lacking, setLacking] = useState(0);
  const askPictures = useCallback(() => setLacking((count) => count + 1), []);
  /** Whether Home has to be loaded when it is seen again: the last load was for nobody, or did not work. */
  const isOwed = useRef(false);
  /** The list on the screen, for work that ends after it changed. */
  const visible = useRef(source);

  const patch = useCallback(
    (of: Slot, values: Partial<State>) => setStates((all) => ({ ...all, [of]: { ...all[of], ...values } })),
    [],
  );

  /** Replaces a list, starting with the page that `first` gives. Tells whether it was the newest request, and rejects only then. */
  const replace = useCallback(
    async ({ slot: of, key, isBehind: isUnseen = false, page }: Source, first: Promise<Loaded>) => {
      const request = ++newest.current[of];
      const toldBefore = told.current;
      // Asked each time, because a page can still arrive meanwhile.
      const wanted = () => (shown.current[of]?.key === key ? shown.current[of].count : 0);
      try {
        let lists = await first;
        while (request === newest.current[of] && lists.next && lists.rest.length < wanted()) {
          lists = append(lists, await page(lists.next));
        }
        if (request !== newest.current[of]) return false;
        // A page that was asked for meanwhile belongs to the list that goes now.
        newest.current[of]++;
        shown.current[of] = { key, count: countOf(lists), moment: lists.moment ?? null };
        stale.current.delete(of);
        if (of === "search") isSearchLoading.current = false;
        if (of === "home") isOwed.current = isUnseen;
        patch(of, { ...empty, lists, key });
        if (toldBefore !== told.current) askPictures();
        return true;
      } catch (error) {
        if (request !== newest.current[of]) return false;
        // A page that was loading before was dropped for this request, so all of them are.
        newest.current[of]++;
        if (of === "search") isSearchLoading.current = false;
        if (shown.current[of]) shown.current[of].moment = null;
        patch(of, { more: "idle" });
        throw error;
      }
    },
    [askPictures, patch],
  );

  /** Tells whether that is over: otherwise a newer request is on its way. */
  const load = useCallback(async () => {
    const from = visible.current;
    if (from.slot === "home") isOwed.current = true;
    isSearchLoading.current = from.slot === "search";
    return replace(from, from.page(null)).catch((error: unknown) => {
      const isGone = from.slot === "list" && error === "not_found";
      if (isGone) patch(from.slot, { gone: from });
      else patch(from.slot, { ...(stale.current.has(from.slot) && empty), failed: from.key });
      return true;
    });
  }, [patch, replace]);

  const state = states[slot];
  const { more } = state;
  const isOwn = state.key === source.key;
  /** Whether the search has only had empty pages, with a next one: it looks through old articles. */
  const isUndecided = view === "search" && isOwn && Boolean(state.lists?.next) && state.lists?.rest.length === 0;

  // A search can take seconds, and news comes every few seconds. So the news waits for its end:
  // otherwise it would begin again each time, and never get there.
  const hasNews = useRef(false);
  const begin = useStable(() => {
    // One that was left before its end goes on.
    hasNews.current = isUndecided;
    if (!isUndecided) void load();
  });
  const onNews = useStable(() => {
    hasNews.current = isUndecided || isSearchLoading.current;
    if (!hasNews.current) void load();
  });
  useEffect(() => {
    // Home was only covered, or can be seen again.
    const isSame = visible.current !== source && visible.current.key === source.key;
    visible.current = source;
    if (!isSame || (isOwed.current && !source.isBehind)) begin();
    return api.onArticlesChanged(onNews);
  }, [api, begin, onNews, source]);
  useEffect(() => {
    if (hasNews.current) onNews();
  });

  useEffect(
    () =>
      api.onPicturesChanged(() => {
        told.current++;
        askPictures();
      }),
    [api, askPictures],
  );
  const putPictures = useCallback(
    (of: Slot, pictures: CardPictures[]) =>
      setStates((all) => {
        const { lists: old } = all[of];
        const lists = old && withPictures(old, pictures);
        return lists === old ? all : { ...all, [of]: { ...all[of], lists } };
      }),
    [],
  );
  const showPictures = useStable(() => {
    const shownNow = state.lists;
    const ids = shownNow ? [...shownNow.priority, ...shownNow.rest].map(({ id }) => id) : [];
    if (!ids.length) return;
    let isNewest = true;
    const toldBefore = told.current;
    api.pictures(ids).then(
      (pictures) => {
        if (!isNewest) return;
        putPictures(slot, pictures);
        if (toldBefore !== told.current) askPictures();
      },
      // The next news asks again.
      () => {},
    );
    return () => {
      isNewest = false;
    };
  });
  useEffect(() => (lacking ? showPictures() : undefined), [lacking, showPictures]);

  /** Only adds: an answer from before may lack what came meanwhile. */
  const addThumbnails = (answer: Promise<CardPictures[]>) =>
    answer.then(
      (pictures) => putPictures(slot, pictures.filter(({ thumbnail }) => thumbnail)),
      // The next time that the user looks asks again.
      () => {},
    );
  const look = useStable((ids: string[]) => {
    if (ids.length === 0 && inView.current.length === 0) return;
    inView.current = ids;
    void addThumbnails(api.picturesInView(ids));
  });
  const onInView = useStable(() => {
    told.current++;
    if (inView.current.length > 0) void addThumbnails(api.pictures(inView.current));
  });
  useEffect(() => api.onInViewChanged(onInView), [api, onInView]);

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
    const toldBefore = told.current;
    patch(slot, { more: "loading" });
    try {
      const page = await source.page(cursor);
      // A newer list has its own pages.
      if (request !== newest.current[slot]) return;
      const longer = append(lists, page);
      shown.current[slot] = { key: source.key, count: countOf(longer), moment: shown.current[slot]?.moment ?? null };
      // Added to the cards of now, which may have got pictures meanwhile.
      setStates((all) => ({ ...all, [slot]: { ...all[slot], lists: append(all[slot].lists ?? lists, page), more: "idle" } }));
      if (toldBefore !== told.current) askPictures();
    } catch {
      if (request === newest.current[slot]) patch(slot, { more: "failed" });
    }
  }

  /**
   * What the list on the screen stands for, when it is that of a folder or feed. Without a list that
   * loaded, this loads it first. `moment` is null when that fails. `isNew` is whether it had failed
   * before, so that the user has not seen what it has now.
   */
  async function momentOfList() {
    const { slot: of, key } = visible.current;
    const known = () => (shown.current[of]?.key === key ? shown.current[of] : null);
    const isNew = hasFailed || known()?.moment === null;
    let isOver = false;
    while (!known()?.moment && !isOver && visible.current.key === key) isOver = await load();
    return { moment: known()?.moment ?? null, isNew };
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
    /** Whether nothing is found so far, and there is more to look through with `loadMore`. */
    isUndecided,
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
    momentOfList,
    loadMore,
    /** The user looks at these cards, which lack a thumbnail, and no longer at those of before. */
    look,
    /** Never rejects. After `isStale`, no list stays as it is, not even when this fails. */
    reload: ({ isStale = false }: { isStale?: boolean } = {}) => {
      if (isStale) stale.current = new Set(["home", "saved", "search", "list"]);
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
