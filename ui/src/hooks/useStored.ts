import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useApi } from "../api/context";

type Update<T> = (value: T) => T;

/**
 * Something that Rust keeps, with the user's changes shown before they are stored. It is asked for
 * again after each change to the articles. `ask` and `keep` must stay the same between renders:
 * `keep` gives back the old value, or parts of it, where nothing changed, so that little renders.
 * `onStored` loads it again, with everything else that shows it, once no more changes wait. It is
 * also asked for again when `basis` changes, which is something else that it depends on.
 */
export function useStored<T>(ask: () => Promise<T>, keep: (old: T | null, next: T) => T, onStored: () => void, basis?: string) {
  const api = useApi();
  const [stored, setStored] = useState<T | null>(null);
  /** The changes on their way. They show over any answer that arrives meanwhile. */
  const [pending, setPending] = useState<Update<T>[]>([]);
  const [failed, setFailed] = useState(false);
  /** Only the newest request may replace it. */
  const newest = useRef(0);
  /** Changes are sent in turn, so that the last one wins in the store too. */
  const last = useRef<Promise<unknown>>(Promise.resolve());
  /** Whether a change was stored that nothing was loaded for yet. */
  const isOwed = useRef(false);

  const load = useCallback(() => {
    const request = ++newest.current;
    return ask().then(
      (next) => {
        if (request !== newest.current) return;
        setStored((old) => keep(old, next));
        setFailed(false);
      },
      () => {
        if (request === newest.current) setFailed(true);
      },
    );
  }, [ask, keep]);

  useEffect(() => {
    void load();
    return api.onArticlesChanged(() => void load());
  }, [api, load, basis]);

  /** Rejects when it is not stored, after taking the change back. */
  async function run(update: Update<T>, write: () => Promise<void>) {
    setPending((all) => [...all, update]);
    const turn = last.current.then(write);
    const own = turn.catch(() => {});
    last.current = own;
    try {
      await turn;
      isOwed.current = true;
      setStored((value) => value && update(value));
    } finally {
      // A held key makes many changes. Only the last one loads again.
      if (last.current === own) {
        if (isOwed.current) onStored();
        else void load();
        isOwed.current = false;
      }
      setPending((all) => all.filter((other) => other !== update));
    }
  }

  const value = useMemo(() => stored && pending.reduce<T>((all, update) => update(all), stored), [stored, pending]);
  return {
    /** Null until it is known. When it cannot be loaded again, the last one stays. */
    value,
    failed: failed && value === null,
    /** Whether a change is on its way. */
    isStoring: pending.length > 0,
    load,
    run,
  };
}
