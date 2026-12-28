import { useEffect, useState } from "react";
import type { Unread } from "../api";
import { useApi } from "../api/context";

/** How many articles are unread. Null until that is known: the counts matter less than the rest. */
export function useUnread(): Unread | null {
  const api = useApi();
  const [unread, setUnread] = useState<Unread | null>(null);
  useEffect(() => {
    /** Only the newest request may replace the counts. */
    let newest = 0;
    const load = () => {
      const request = ++newest;
      // After a failure the last counts stay.
      api.unread().then((next) => request === newest && setUnread(next), () => {});
    };
    load();
    const stop = api.onArticlesChanged(load);
    return () => {
      newest = -1;
      stop();
    };
  }, [api]);
  return unread;
}
