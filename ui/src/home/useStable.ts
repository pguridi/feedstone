import { useCallback, useLayoutEffect, useRef } from "react";

/** The same function for as long as the component is there, which calls the newest `run`. */
export function useStable<Args extends unknown[], Result>(run: (...args: Args) => Result) {
  const latest = useRef(run);
  useLayoutEffect(() => {
    latest.current = run;
  });
  return useCallback((...args: Args) => latest.current(...args), []);
}
