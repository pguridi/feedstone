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
  const [places, setPlaces] = useState<{ [view in View]?: { id: string; index: number } }>({});
  const [reading, setReading] = useState<Card | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  /** An article that comes back and should then be the current one. */
  const [awaited, setAwaited] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ on: "list" | "reader" }>({ on: "list" });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const setPlace = (index: number, id = cards[index]!.id) => setPlaces((all) => ({ ...all, [view]: { id, index } }));

  const place = places[view];
  const found = cards.findIndex(({ id }) => id === place?.id);
  // An open article stays the current one after it left the list. Its place is before `index`.
  const isGone = reading !== null && found < 0;
  const index = found >= 0 ? found : Math.min(place?.index ?? 0, isGone ? cards.length : cards.length - 1);
  const current = reading ? (cards[found] ?? refreshed(reading)) : (cards[index] ?? null);
  // Another article took the place of the current one, or it moved.
  if (!isGone && current && (current.id !== place?.id || index !== place.index)) setPlace(index);

  const back = awaited === null ? -1 : cards.findIndex(({ id }) => id === awaited);
  if (back >= 0) {
    setAwaited(null);
    setPlace(back);
    setFocus({ on: "list" });
  }

  const at = (by: 1 | -1) => cards[isGone && by === 1 ? index : index + by];

  const goTo = (card: Card) => {
    setAwaited(null);
    setPlace(cards.indexOf(card));
  };
  const show = (id: string) => {
    setOpenId(id);
    markRead(id);
  };
  const close = () => {
    clearTimeout(timer.current);
    setReading(null);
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
    canMove: (by: 1 | -1) => at(by) !== undefined,
    move: (by: 1 | -1) => {
      const next = at(by);
      if (!next) return;
      goTo(next);
      // The arrows go on working in a list beside the reader.
      const isInList = document.activeElement?.closest(`[${LIST}]`);
      setFocus({ on: reading && !isInList ? "reader" : "list" });
      if (!reading) return;
      setReading(next);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => show(next.id), SETTLE);
    },
    /** Makes an article that is on the screen the current one, unless another one is open. */
    follow: (id: string) => {
      const card = cards.find((entry) => entry.id === id);
      if (card && !reading) goTo(card);
    },
    /** Goes to the article after the current one, or before it at the end. Returns its ID. */
    leave: () => {
      const next = at(1) ?? at(-1);
      if (reading) close();
      if (next) goTo(next);
      setFocus({ on: "list" });
      return next?.id;
    },
    /** Goes to an article as soon as it is back in the list, unless another one is open. */
    returnTo: (id: string) => {
      if (!reading) setAwaited(id);
    },
    open: (id: string) => {
      const card = cards.find((entry) => entry.id === id);
      if (!card) return;
      clearTimeout(timer.current);
      goTo(card);
      setReading(card);
      show(id);
      setFocus({ on: "reader" });
    },
    close,
    focusList: () => setFocus({ on: "list" }),
  };
}

export type Selection = ReturnType<typeof useSelection>;
