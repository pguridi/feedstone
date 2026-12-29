import { useEffect, useMemo, useRef, useState } from "react";
import type { Card } from "../api";
import type { Articles } from "./useArticles";

/** Holding J passes over articles. They are not opened, because opening marks as read. */
const SETTLE = 150;

/** Marks the lists in the page, to know whether the focus is in one. */
export const LIST = "data-article-list";

/** What the reader shows in the place of the open article: an old version of it, or what changed. */
export type OtherText = {
  /** Whether there is a change after the current one. */
  canGoOn: boolean;
  /** The same for one before it. */
  canGoBack: boolean;
  step(by: 1 | -1): void;
};

/**
 * The one current article: it is highlighted, has the focus, and is what every key acts on. An
 * open article is always the current one. Each list remembers its own, until another search or
 * folder takes its place.
 */
export function useSelection({ slot, key, priority, rest, refreshed, markRead }: Articles) {
  const cards = useMemo(() => [...priority, ...rest], [priority, rest]);
  const [places, setPlaces] = useState<{ [slot in Articles["slot"]]?: { key: string; card: Card; index: number } }>({});
  /** What the reader shows. While J is held, it stays behind the current article. */
  const [openId, setOpenId] = useState<string | null>(null);
  const [otherText, setOtherText] = useState<OtherText | null>(null);
  /** An article that comes back and should then be the current one. */
  const [awaited, setAwaited] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ on: "list" | "reader" | "field" }>({ on: "list" });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const indexOf = (id?: string | null) => cards.findIndex((card) => card.id === id);
  const setPlace = (index: number, card = cards[index]!) => setPlaces((all) => ({ ...all, [slot]: { key, card, index } }));

  const isReading = openId !== null;
  const last = places[slot];
  // The results of another search start at the top, but an open article stays the current one.
  const place = last?.key === key ? last : isReading && last ? { ...last, index: 0 } : undefined;
  const found = indexOf(place?.card.id);
  // An open article stays the current one after it left the list. Its place is before `index`.
  const isGone = isReading && place !== undefined && found < 0;
  const index = found >= 0 ? found : Math.min(place?.index ?? 0, isGone ? cards.length : cards.length - 1);
  const current = isGone ? refreshed(place.card) : (cards[index] ?? null);
  // Another article took the place of the current one, or it moved.
  if (!isGone && current && (current.id !== place?.card.id || index !== place.index)) setPlace(index);

  const back = indexOf(awaited);
  if (back >= 0) {
    setAwaited(null);
    setPlace(back);
    setFocus({ on: "list" });
  }

  const at = (by: 1 | -1) => (isGone && by === 1 ? index : index + by);

  const goTo = (index: number) => {
    setAwaited(null);
    setPlace(index);
  };
  const show = (card: Card) => {
    setOpenId(card.id);
    markRead(card);
  };
  const openAt = (index: number, card: Card) => {
    clearTimeout(timer.current);
    setAwaited(null);
    setPlace(index, card);
    show(card);
    setFocus({ on: "reader" });
  };
  const open = (id: string) => {
    const index = indexOf(id);
    if (index >= 0) openAt(index, cards[index]!);
  };
  /** Gives the focus back to the list or to the search field, also when nothing is open. */
  const close = (on: "list" | "field" = "list") => {
    clearTimeout(timer.current);
    setAwaited(null);
    setOpenId(null);
    setFocus({ on });
  };

  return {
    selectedId: current?.id ?? null,
    /** The article that the reader shows. */
    openId,
    /** While there is one, nothing may happen to the article: the user does not see it. */
    otherText,
    setOtherText,
    /** Where the focus should go. Each request is a new object. */
    focus,
    current,
    canMove: (by: 1 | -1) => cards[at(by)] !== undefined,
    move: (by: 1 | -1) => {
      const next = cards[at(by)];
      if (!next) return;
      goTo(at(by));
      // The arrows go on working in a list beside the reader.
      const isInList = document.activeElement?.closest(`[${LIST}]`);
      setFocus({ on: isReading && !isInList ? "reader" : "list" });
      if (!isReading) return;
      clearTimeout(timer.current);
      timer.current = setTimeout(() => show(next), SETTLE);
    },
    /** Makes an article that is on the screen the current one, unless another one is open. */
    follow: (id: string) => {
      const index = indexOf(id);
      if (index >= 0 && !isReading) goTo(index);
    },
    /** Goes to the article after the current one, or before it at the end. Returns its ID. */
    leave: () => {
      const next = [at(1), at(-1)].find((index) => cards[index]);
      close();
      if (next === undefined) return undefined;
      goTo(next);
      return cards[next]!.id;
    },
    /** Goes to an article as soon as it is back in the list, unless another one is open. */
    returnTo: (id: string) => {
      if (!isReading) setAwaited(id);
    },
    open,
    /**
     * Opens an article that may not be in the list. It is then like one that left the list while it was
     * open, right before the current one, so that J, K and closing go on from there.
     */
    openCard: (card: Card) => {
      if (indexOf(card.id) >= 0) return open(card.id);
      openAt(Math.max(index, 0), card);
    },
    close,
    /** Gives the focus back to the reader or the list after something that had it went away. */
    refocus: () => setFocus({ on: isReading ? "reader" : "list" }),
    /** The search field has the focus, and what arrives in the list must not take it. */
    stayInField: () => {
      setAwaited(null);
      setFocus((now) => (now.on === "field" ? now : { on: "field" }));
    },
  };
}

export type Selection = ReturnType<typeof useSelection>;
