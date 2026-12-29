import { useEffect, useRef } from "react";
import type { Card } from "../api";
import { useStable } from "../hooks/useStable";

/** How long the same cards stay on the screen before the user counts as looking at them, in milliseconds. */
const REST = 250;

/**
 * Tells `look` which of the cards on the screen lack a picture, once the user rests there, and with none when
 * that is over. The same cards are told once: what they still lack then is on its way or not to be had.
 */
export function useInView(cards: Card[], look: (ids: string[]) => void) {
  const isLooking = useRef(false);
  const tell = useStable((ids: string[]) => {
    if (ids.length > 0 || isLooking.current) look(ids);
    isLooking.current = ids.length > 0;
  });
  const onRest = useStable(() => tell(cards.filter(({ thumbnail }) => !thumbnail).map(({ id }) => id)));
  const shown = cards.map(({ id }) => id).join(" ");
  useEffect(() => {
    const timer = setTimeout(onRest, REST);
    return () => clearTimeout(timer);
  }, [shown, onRest]);
  useEffect(() => () => tell([]), [tell]);
}
