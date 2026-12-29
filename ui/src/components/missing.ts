import { useSyncExternalStore } from "react";

/** How many names are kept. A list that is longer asks again for its oldest ones. */
const LIMIT = 1000;

/** The small copies that were not there, oldest first. A list throws its rows away and draws them again, so they cannot know. */
const missing = new Set<string>();
/** Counts up when all of them are worth another try. */
let round = 0;
const listeners = new Set<() => void>();

export const isMissing = (file: string) => missing.has(file);

export function setMissing(file: string) {
  missing.add(file);
  if (missing.size > LIMIT) missing.delete(missing.values().next().value!);
}

/** To be called when files arrived: one that was missing can be there now, with the same name. */
export function retryMissing() {
  missing.clear();
  round++;
  listeners.forEach((listener) => listener());
}

const listen = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

/** Another number after each `retryMissing`. */
export const useRound = () => useSyncExternalStore(listen, () => round);
