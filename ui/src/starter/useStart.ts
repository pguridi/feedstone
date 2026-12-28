import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ReadingLanguage } from "../api";
import { useApi } from "../api/context";
import { useShown } from "../hooks/useShown";

/**
 * Adds the bundled feeds of some topics. It takes a while, so this lives above the screens, which
 * people can leave meanwhile. `onStarted` is told whether the form was still there.
 */
export function useStart(onStarted: (isLeaving: boolean) => void) {
  const { t } = useTranslation();
  const api = useApi();
  const [state, setState] = useState<"idle" | "adding" | "failed">("idle");
  const { show, shown } = useShown(() => setState((now) => (now === "failed" ? "idle" : now)));

  return {
    state,
    show,
    /** Whether they were added. */
    start: async (topics: string[], languages: ReadingLanguage[]): Promise<boolean> => {
      if (state === "adding") return false;
      setState("adding");
      try {
        const count = await api.addStarter(topics, languages);
        toast.success(t("starter.started", { count }));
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
