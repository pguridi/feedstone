import { useEffect, useMemo, useRef, useState } from "react";
import type { Card } from "../api";
import type { Articles } from "./useArticles";

/** Holding J passes over articles. They are not opened, because opening marks as read. */
const SETTLE = 150;

/** Which article is selected, and which one is open. */
export function useSelection({ view, priority, rest, markRead }: Articles) {
  const cards = useMemo(() => [...priority, ...rest], [priority, rest]);
  const [stored, setStored] = useState<{ view: string; id: string; index: number } | null>(null);
  const [reading, setReading] = useState<Card | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ on: "list" | "reader" }>({ on: "list" });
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

  const select = (id: string, at = index) => {
    setStored({ view, id, index: at });
    setFocus({ on: "list" });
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
    selectedId: selected?.id ?? null,
    /** The article that the reader shows. */
    openId,
    /** Where the focus should go. Each request is a new object. */
    focus,
    /** The article that commands act on. An open one may have left the list. */
    target: reading ? (cards.find(({ id }) => id === reading.id) ?? reading) : selected,
    /** The article after another one, or before it when it is the last. */
    neighbour: (id: string) => {
      const at = cards.findIndex((card) => card.id === id);
      return at < 0 ? null : (cards[at + 1] ?? cards[at - 1] ?? null);
    },
    canMove: (by: 1 | -1) => cards[index + by] !== undefined,
    move: (by: 1 | -1) => {
      const next = cards[index + by];
      if (!next) return;
      select(next.id, index + by);
      if (!reading) return;
      setReading(next);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => show(next.id), SETTLE);
    },
    select: (id: string) => select(id),
    open: (id: string) => {
      const at = cards.findIndex((card) => card.id === id);
      if (at < 0) return;
      clearTimeout(timer.current);
      setStored({ view, id, index: at });
      setReading(cards[at]!);
      show(id);
      setFocus({ on: "reader" });
    },
    close,
  };
}

export type Selection = ReturnType<typeof useSelection>;
