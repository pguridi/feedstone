import { useSyncExternalStore } from "react";

/** The other side of `max-[1000px]`, below which the sidebar has only icons. */
const query = "(min-width: 1000px)";

function subscribe(onChange: () => void) {
  const window = matchMedia(query);
  window.addEventListener("change", onChange);
  return () => window.removeEventListener("change", onChange);
}

/** Whether the sidebar has room for names. For what should not even be there without it. */
export const useIsWide = () => useSyncExternalStore(subscribe, () => matchMedia(query).matches);
