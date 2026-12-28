import { useState } from "react";

/**
 * The most feeds that waited for their first check since none did, such as after an import. It
 * belongs above the screens, so that it sees every number. `unchecked` is that of `Unread`.
 */
export function useCheckTotal(unchecked = 0): number {
  const [highest, setHighest] = useState(0);
  const total = unchecked && Math.max(unchecked, highest);
  if (total !== highest) setHighest(total);
  return total;
}
