import { useEffect, useMemo, useRef, useState } from "react";
import type { Card } from "../api";
import type { Articles, View } from "./useArticles";

/** Holding J passes over articles. They are not opened, because opening marks as read. */
const SETTLE = 150;

/** Marks the lists in the page, to know whether the focus is in one. */
export const LIST = "data-article-list";

/**
 * The one current article: it is highlighted, has the focus, and is what every key acts on. An
 * open article is always the current one. Each list remembers its own.
 */
export function useSelection({ view, priority, rest, refreshed, markRead }: Articles) {
  const cards = useMemo(() => [...priority, ...rest], [priority, rest]);
  const [places, setPlaces] = useState<{ [view in View]?: { card: Card; index: number } }>({});
  /** What the reader shows. While J is held, it stays behind the current article. */
  const [openId, setOpenId] = useState<string | null>(null);
  /** An article that comes back and should then be the current one. */
  const [awaited, setAwaited] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ on: "list" | "reader" }>({ on: "list" });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const indexOf = (id?: string | null) => cards.findIndex((card) => card.id === id);
  const setPlace = (index: number) => setPlaces((all) => ({ ...all, [view]: { card: cards[index]!, index } }));

  const place = places[view];
  const found = indexOf(place?.card.id);
  const isReading = openId !== null;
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
  const show = (id: string) => {
    setOpenId(id);
    markRead(id);
  };
  /** Gives the focus back to the list, also when nothing is open. */
  const close = () => {
    clearTimeout(timer.current);
    setOpenId(null);
    setFocus({ on: "list" });
  };

  return {
    selectedId: current?.id ?? null,
    /** The article that the reader shows. */
    openId,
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
      timer.current = setTimeout(() => show(next.id), SETTLE);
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
    open: (id: string) => {
      const index = indexOf(id);
      if (index < 0) return;
      clearTimeout(timer.current);
      goTo(index);
      show(id);
      setFocus({ on: "reader" });
    },
    close,
  };
}

export type Selection = ReturnType<typeof useSelection>;
