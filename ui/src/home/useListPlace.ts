import type { Virtualizer } from "@tanstack/react-virtual";
import { type PointerEvent, type RefObject, useLayoutEffect, useRef } from "react";
import type { Selection } from "./useSelection";

type Row = { kind: string; key: string };

/**
 * Keeps a list in its place: it scrolls to the current article and gives it the focus when a
 * command asks for it, stays still when articles arrive above, keeps the current article in view
 * when sizes change, and lets it follow the user's own scrolling. Returns the handlers for the
 * element that scrolls.
 */
export function useListPlace({ rows, current, selection, scroller, virtual, heading }: {
  rows: Row[];
  /** The row of the current article, or -1 when this list does not have it. */
  current: number;
  selection: Selection;
  scroller: RefObject<HTMLDivElement | null>;
  virtual: Virtualizer<HTMLDivElement, HTMLElement>;
  /** The height at the top that the heading covers. */
  heading: number;
}) {
  const { focus, openId, selectedId, follow } = selection;
  const isReading = openId !== null;
  /** A row that should stay where it is on the screen, and the rows it was taken from. */
  const anchor = useRef<{ rows: Row[]; key: string; top: number } | null>(null);
  /** The last request for the focus that the list has scrolled for. */
  const handled = useRef<typeof focus>(undefined);
  /** The row may only be drawn after the list has scrolled to it. */
  const wantsFocus = useRef(false);
  /** Set while the list scrolls to the current article by itself. */
  const revealing = useRef<object | null>(null);

  const isInView = (index: number) => {
    const { scrollTop, clientHeight } = scroller.current!;
    const row = virtual.measurementsCache[index];
    return row !== undefined && row.start >= scrollTop + heading - 1 && row.end <= scrollTop + clientHeight + 1;
  };

  // The user scrolled the current article away. The nearest one on the screen takes over, because
  // no key may act on an article that cannot be seen.
  const followScroll = () => {
    if (revealing.current || isReading || current < 0 || isInView(current)) return;
    const isSeen = (row: Row, index: number) => row.kind === "card" && isInView(index);
    const isAbove = virtual.measurementsCache[current]!.start < scroller.current!.scrollTop + heading;
    const next = isAbove ? rows.find(isSeen) : rows.findLast(isSeen);
    if (next) follow(next.key);
  };

  const reveal = () => {
    const request = { height: scroller.current!.clientHeight };
    revealing.current = request;
    // The first article brings its heading back into view.
    virtual.scrollToIndex(current === 1 ? 0 : current, {
      onSettled: (reached) => {
        if (revealing.current !== request) return;
        revealing.current = null;
        if (!scroller.current) return;
        // The window changed on the way, or the user scrolled, which can also end as reached.
        if (reached && scroller.current.clientHeight !== request.height) latest.current.reveal();
        else latest.current.followScroll();
      },
    });
  };

  // A smaller window or taller rows can push the current article out of view. The anchor tells
  // whether it was in view before. In a window too small for a row it never is, so this ends.
  const keepInView = () => {
    if (revealing.current || current < 0 || anchor.current?.key !== selectedId || isInView(current)) return;
    // The user has just scrolled, and `followScroll` is about to hear of it.
    if (Math.abs(scroller.current!.scrollTop - (virtual.scrollOffset ?? 0)) >= 1) return;
    reveal();
  };

  const latest = useRef({ followScroll, keepInView, reveal });
  useLayoutEffect(() => {
    latest.current = { followScroll, keepInView, reveal };
  });
  // It ends together with the list: a moment later it would still hear that the list lost its size.
  useLayoutEffect(() => {
    // Not every new size draws the list again.
    const observer = new ResizeObserver(() => latest.current.keepInView());
    observer.observe(scroller.current!);
    return () => observer.disconnect();
  }, [scroller]);

  const setAnchor = () => {
    const { scrollTop } = scroller.current!;
    const first = virtual.getVirtualItemForOffset(scrollTop + heading)?.index ?? 0;
    const index = current >= 0 && isInView(current) ? current : first;
    anchor.current = { rows, key: rows[index]!.key, top: virtual.measurementsCache[index]!.start - scrollTop };
  };

  /** At the top, new articles show, as long as the current one stays in view. */
  const restoreAnchor = ({ key, top }: { key: string; top: number }) => {
    const list = scroller.current!;
    const index = rows.findIndex((row) => row.key === key);
    if (index >= 0 && list.scrollTop > 0) {
      const wanted = virtual.measurementsCache[index]!.start - top;
      if (Math.abs(wanted - list.scrollTop) < 1) return;
      list.scrollTo({ top: wanted });
      // Without waiting for the browser, or the rows of the old place would show for a moment.
      list.dispatchEvent(new Event("scroll"));
    } else if (current >= 0 && (key === selectedId || !isReading) && !isInView(current)) reveal();
  };

  useLayoutEffect(() => {
    const list = scroller.current!;
    if (anchor.current && anchor.current.rows !== rows) restoreAnchor(anchor.current);
    if (current >= 0 && handled.current !== focus) {
      handled.current = focus;
      wantsFocus.current = focus.on === "list";
      reveal();
    }
    keepInView();
    setAnchor();

    if (current < 0) return;
    const row = list.querySelector<HTMLElement>("[aria-current=true]");
    const focused = document.activeElement;
    const isOnOldRow = focused !== row && list.contains(focused) && focused!.closest("li") !== null;
    // The row that had the focus is gone or no longer the current one, or nothing had it yet.
    // Not while the search field waits for it: its text would become commands.
    if (!isReading && focus.on !== "field" && (focused === document.body || isOnOldRow)) wantsFocus.current = true;
    if (!wantsFocus.current || !row) return;
    wantsFocus.current = false;
    row.focus({ preventScroll: true });
  });

  /** The user takes over. The library may only notice later, and a key can come before that. */
  const yieldToUser = () => {
    revealing.current = null;
    virtual.cancelScroll();
  };
  const onScroll = () => {
    // The library scrolled for what was drawn before. The effect puts the list in its place.
    if (anchor.current?.rows !== rows || handled.current !== focus) return;
    followScroll();
    setAnchor();
  };
  return {
    onScroll,
    onWheel: yieldToUser,
    onPointerDown: (event: PointerEvent) => {
      // The scrollbar, not a row.
      if (event.target === event.currentTarget) yieldToUser();
    },
  };
}
