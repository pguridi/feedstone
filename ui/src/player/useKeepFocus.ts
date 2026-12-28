import { type RefObject, useLayoutEffect, useRef } from "react";

/** For something that can go away while it has the focus: `next` then gets it, and not the page. */
export function useKeepFocus<T extends HTMLElement>(next: RefObject<HTMLElement | null>) {
  const element = useRef<T>(null);
  useLayoutEffect(() => {
    const leaving = element.current!;
    const staying = next.current;
    // This runs before the element is taken off the page.
    return () => {
      if (leaving.contains(document.activeElement)) staying?.focus({ preventScroll: true });
    };
  }, [next]);
  return element;
}
