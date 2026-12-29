import { useEffect } from "react";
import type { Card } from "../api";
import { useStable } from "../hooks/useStable";

/** How long the same cards stay on the screen before the user counts as looking at them, in milliseconds. */
const REST = 250;

/**
 * Tells `look` which of the cards on the screen lack a picture, once the user rests there, and with none when
 * that is over. The same cards are told once: what they still lack then is on its way or not to be had. Only when
 * the network is back they are told again.
 */
export function useInView(cards: Card[], look: (ids: string[]) => void) {
  const onRest = useStable(() => look(cards.filter(({ thumbnail }) => !thumbnail).map(({ id }) => id)));
  const shown = cards.map(({ id }) => id).join(" ");
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const rest = () => {
      clearTimeout(timer);
      timer = setTimeout(onRest, REST);
    };
    rest();
    window.addEventListener("online", rest);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("online", rest);
    };
  }, [shown, onRest]);
  useEffect(() => () => look([]), [look]);
}
