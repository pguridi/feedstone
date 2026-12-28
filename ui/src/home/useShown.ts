import { useCallback, useRef } from "react";
import { useStable } from "./useStable";

/**
 * Whether a form is on the screen, for work that people can leave behind. Such work lives above the
 * screens, and tells its result in a message when the form is gone. "leaves" is a form that goes
 * away once there is a feed. `onHide` runs when it goes.
 */
export function useShown(onHide: () => void) {
  const how = useRef<"stays" | "leaves" | null>(null);
  const hide = useStable(onHide);
  /** For an effect of the form. */
  const show = useCallback((next: "stays" | "leaves") => {
    how.current = next;
    return () => {
      how.current = null;
      hide();
    };
  }, [hide]);
  return { show, shown: useCallback(() => how.current, []) };
}
