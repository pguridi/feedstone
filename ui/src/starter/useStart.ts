import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ReadingLanguage } from "../api";
import { useApi } from "../api/context";
import { useShown } from "../hooks/useShown";
import type { OwnLanguages } from "../settings/useReadingLanguages";

/**
 * Follows feeds of the catalogue. It takes a while, so this lives above the screens, which
 * people can leave meanwhile. `onStarted` is told whether the form was still there. `seeAll` opens
 * Discover, for who would rather choose each feed, so what was chosen stays here meanwhile.
 */
export function useStart(onStarted: (isLeaving: boolean) => void, seeAll: () => void) {
  const { t } = useTranslation();
  const api = useApi();
  const [state, setState] = useState<"idle" | "adding" | "failed">("idle");
  /** IDs of topics. */
  const [topics, setTopics] = useState<string[]>([]);
  const [languages, setLanguages] = useState<ReadingLanguage[] | null>(null);
  const { show, shown } = useShown(() => setState((now) => (now === "failed" ? "idle" : now)));

  return {
    state,
    show,
    seeAll,
    topics,
    setTopics,
    /** As `useReadingLanguages` takes them. */
    languages: [languages, setLanguages] as OwnLanguages,
    /** Whether they were added. */
    start: async (ids: string[]): Promise<boolean> => {
      if (state === "adding") return false;
      setState("adding");
      try {
        const count = await api.followCatalogue(ids);
        // None are new when it was pressed again before the form went away.
        if (count > 0) toast.success(t("feeds.move.added", { count }));
        setState("idle");
        onStarted(shown() !== null);
        return true;
      } catch {
        if (shown() === null) toast.error(t("starter.failed"));
        setState(shown() === null ? "idle" : "failed");
        return false;
      }
    },
  };
}

export type Starting = ReturnType<typeof useStart>;
