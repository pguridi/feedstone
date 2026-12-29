import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { Topics } from "../api";
import { useApi } from "../api/context";
import { useShown } from "../hooks/useShown";
import { useStored } from "../hooks/useStored";

/** The list is a part of the app, so it stays the same object, and what shows its names does not render. */
const keepSame = (old: Topics | null, next: Topics): Topics =>
  old && JSON.stringify(old) === JSON.stringify(next) ? old : { ...next, all: old?.all ?? next.all };

/**
 * The topics and what the user chose. Called once, in `Main`. `onStored` loads again all that a
 * choice shows in. A choice that is not stored stays as it is on the screen, to try it again.
 */
export function useTopics(onStored: () => void) {
  const { t } = useTranslation();
  const api = useApi();
  const { value: topics, failed, load, run, isStoring } = useStored(api.topics, keepSame, onStored);
  const [unstored, setUnstored] = useState<string[] | null>(null);
  /** How many choices were made. Each has all topics, so only the last one matters. */
  const count = useRef(0);
  const { show, shown } = useShown(() => {});

  /** Rejects when they are not stored. */
  async function store(ids: string[]) {
    const own = ++count.current;
    await run((all) => ({ ...all, chosen: ids }), () => api.setTopics(ids));
    if (own === count.current) setUnstored(null);
  }

  async function choose(ids: string[]) {
    const stored = store(ids);
    const own = count.current;
    try {
      await stored;
    } catch {
      if (own !== count.current) return;
      setUnstored(ids);
      if (shown() === null) toast.error(t("settings.topics.not_stored"));
    }
  }

  return {
    /** Null until they are known. */
    topics,
    failed,
    load,
    isStoring,
    store,
    /** What the screen shows as chosen, stored or not. */
    chosen: unstored ?? topics?.chosen ?? [],
    choose: (ids: string[]) => {
      setUnstored(null);
      void choose(ids);
    },
    /** Tries again to store the last choice, which shows meanwhile. Null when it was stored. */
    retry: unstored && (() => choose(unstored)),
    /** For an effect of the screen that chooses them. */
    show,
  };
}

export type ChosenTopics = ReturnType<typeof useTopics>;
