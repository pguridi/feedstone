import { useCallback, useRef, useState } from "react";

/** The lists that are no topic of the taxonomy. */
export const FOR_YOU = "for_you";
export const ALL = "all";

/** How many feeds a list shows at first, and how many more each time. */
export const PAGE = 50;

/** What Discover shows. It lives above the screen, so that it is still there after another one. */
export function usePlace() {
  const [view, setView] = useState<{
    /** A topic, `FOR_YOU` or `ALL`. Null until the user chooses. */
    topic: string | null;
    search: string;
    count: number;
  }>({ topic: null, search: "", count: PAGE });
  const top = useRef(0);
  return {
    ...view,
    /** Another list starts with its first feeds. */
    show: (next: { topic?: string; search?: string }) => setView((now) => ({ ...now, ...next, count: PAGE })),
    showMore: () => setView((now) => ({ ...now, count: now.count + PAGE })),
    keepScroll: useCallback((to: number) => void (top.current = to), []),
    lastScroll: useCallback(() => top.current, []),
  };
}

export type Place = ReturnType<typeof usePlace>;
