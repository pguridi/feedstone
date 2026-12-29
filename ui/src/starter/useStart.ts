import { useRef, useState } from "react";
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
 * `storeTopics` rejects when they are not stored.
 */
export function useStart(onStarted: (isLeaving: boolean) => void, seeAll: () => void, storeTopics: (ids: string[]) => Promise<void>) {
  const { t } = useTranslation();
  const api = useApi();
  const [state, setState] = useState<"idle" | "adding" | "failed">("idle");
  /** IDs of topics. */
  const [topics, setTopics] = useState<string[]>([]);
  const languages: OwnLanguages = useState<ReadingLanguage[] | null>(null);
  /** The topics that a Start stored which then failed. */
  const tried = useRef<string[]>([]);
  const { show, shown } = useShown(() => setState((now) => (now === "failed" ? "idle" : now)));

  return {
    state,
    show,
    seeAll,
    topics,
    setTopics,
    languages,
    /** Follows these feeds and keeps the topics that were chosen for them. Whether they were added. */
    start: async (ids: string[], topics: string[]): Promise<boolean> => {
      if (state === "adding") return false;
      setState("adding");
      try {
        // Before the feeds: with one of them the form is gone, and nobody could try again.
        const before = (await api.topics()).chosen.filter((id) => !tried.current.includes(id));
        const added = topics.filter((id) => !before.includes(id));
        await storeTopics([...before, ...added]);
        tried.current = added;
        const count = await api.followCatalogue(ids);
        tried.current = [];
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
