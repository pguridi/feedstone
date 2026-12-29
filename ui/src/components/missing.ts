import { useSyncExternalStore } from "react";
import { createStore } from "@/hooks/createStore";

/** How many names are kept. A list that is longer asks again for its oldest ones. */
const LIMIT = 1000;

/**
 * The small copies that were not there, oldest first. A list throws its rows away and draws them again, so
 * they cannot know. It is another set each time that all of them are worth another try.
 */
const missing = createStore(new Set<string>());

/** Renders again only when there is another set. */
export const useMissing = (): ReadonlySet<string> => useSyncExternalStore(missing.subscribe, missing.get);

export function setMissing(file: string) {
  const files = missing.get();
  files.add(file);
  if (files.size > LIMIT) files.delete(files.values().next().value!);
}

/** To be called when files arrived: one that was missing can be there now, with the same name. */
export const retryMissing = () => missing.set(new Set());
