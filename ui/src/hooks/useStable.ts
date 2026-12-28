import { useCallback, useLayoutEffect, useRef, useState } from "react";

/** The same function for as long as the component is there, which calls the newest `run`. */
export function useStable<Args extends unknown[], Result>(run: (...args: Args) => Result) {
  const latest = useRef(run);
  useLayoutEffect(() => {
    latest.current = run;
  });
  return useCallback((...args: Args) => latest.current(...args), []);
}

/** Like `useStable`, for an object of functions that always has the same names. */
export function useStableAll<All extends { [Name in keyof All]: (...args: never[]) => void }>(all: All): All {
  const run = useStable((name: keyof All, args: never[]) => all[name](...args));
  const [stable] = useState(() =>
    Object.fromEntries((Object.keys(all) as (keyof All)[]).map((name) => [name, (...args: never[]) => run(name, args)])) as All);
  return stable;
}
