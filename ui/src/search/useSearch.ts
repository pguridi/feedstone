import { useEffect, useRef, useState } from "react";

/** How long typing has to stop before the search runs. */
const PAUSE = 200;

/** What is typed in the search field, and what is searched for. Both stay while another screen is shown. */
export function useSearch() {
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const ask = (next: string) => {
    clearTimeout(timer.current);
    setQuery(next.trim());
  };
  return {
    text,
    query,
    type: (next: string) => {
      setText(next);
      clearTimeout(timer.current);
      if (next.trim()) timer.current = setTimeout(() => ask(next), PAUSE);
      else ask(next);
    },
    /** Searches without waiting. */
    submit: () => ask(text),
  };
}

export type Search = ReturnType<typeof useSearch>;
