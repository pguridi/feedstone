import { useState } from "react";

/**
 * Counts how many new feeds were checked, such as after an import. It belongs above the screens, so
 * that it sees every number. `unchecked` is that of `Unread`, once it is known, because 0
 * means that all were checked.
 */
export function useCheckProgress(unchecked: number | undefined) {
  /** The most feeds that waited since none did. */
  const [highest, setHighest] = useState(0);
  if (unchecked === undefined) return null;
  const total = unchecked && Math.max(unchecked, highest);
  if (total !== highest) setHighest(total);
  return { unchecked, total };
}

export type Progress = ReturnType<typeof useCheckProgress>;
