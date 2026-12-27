import { useEffect, useRef, useState } from "react";
import type { Card } from "../api";
import type { Articles } from "./useArticles";

/** Holding J passes over articles. They are not opened, because opening marks as read. */
const SETTLE = 150;

/** Which article is selected, and which one is open. */
export function useSelection({ view, priority, rest, markRead }: Articles) {
  const cards = [...priority, ...rest];
  const [stored, setStored] = useState<{ view: string; id: string; index: number } | null>(null);
  const [reading, setReading] = useState<Card | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ on: "list" | "reader"; count: number }>({ on: "list", count: 0 });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  // When the selected article is gone, the one that took its place is selected.
  const last = stored?.view === view ? stored : null;
  const found = cards.findIndex(({ id }) => id === last?.id);
  const index = found >= 0 ? found : Math.min(last?.index ?? 0, cards.length - 1);
  const selected = cards[index] ?? null;
  if (selected && (selected.id !== last?.id || index !== last.index)) {
    setStored({ view, id: selected.id, index });
  }

  const moveFocus = (on: "list" | "reader") => setFocus(({ count }) => ({ on, count: count + 1 }));
  const select = (id: string) => {
    setStored({ view, id, index });
    moveFocus("list");
  };
  const show = (id: string) => {
    setOpenId(id);
    markRead(id);
  };
  const close = () => {
    clearTimeout(timer.current);
    setReading(null);
    setOpenId(null);
    moveFocus("list");
  };

  return {
    selectedId: selected?.id ?? null,
    /** The article that the reader shows. */
    openId,
    /** Where the focus should go. Each request has another count. */
    focus,
    /** The article that commands act on. An open one may have left the list. */
    target: reading ? (cards.find(({ id }) => id === reading.id) ?? reading) : selected,
    /** The article after another one, or before it when it is the last. */
    neighbour: (id: string) => {
      const at = cards.findIndex((card) => card.id === id);
      return at < 0 ? null : (cards[at + 1] ?? cards[at - 1] ?? null);
    },
    has: (id: string) => cards.some((card) => card.id === id),
    canMove: (by: 1 | -1) => cards[index + by] !== undefined,
    move: (by: 1 | -1) => {
      const next = cards[index + by];
      if (!next) return;
      select(next.id);
      if (!reading) return;
      setReading(next);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => show(next.id), SETTLE);
    },
    select,
    open: (id: string) => {
      const card = cards.find((entry) => entry.id === id);
      if (!card) return;
      clearTimeout(timer.current);
      setStored({ view, id, index });
      setReading(card);
      show(id);
      moveFocus("reader");
    },
    close,
  };
}

export type Selection = ReturnType<typeof useSelection>;
