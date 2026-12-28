import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useApi } from "../api/context";
import { useShown } from "../hooks/useShown";

/**
 * Follows feeds of the catalogue. It takes a while, so this lives above the screens, which
 * people can leave meanwhile. `onStarted` is told whether the form was still there. `seeAll` opens
 * Discover, for who would rather choose each feed.
 */
export function useStart(onStarted: (isLeaving: boolean) => void, seeAll: () => void) {
  const { t } = useTranslation();
  const api = useApi();
  const [state, setState] = useState<"idle" | "adding" | "failed">("idle");
  const { show, shown } = useShown(() => setState((now) => (now === "failed" ? "idle" : now)));

  return {
    state,
    show,
    seeAll,
    /** Whether they were added. */
    start: async (ids: string[]): Promise<boolean> => {
      if (state === "adding") return false;
      setState("adding");
      try {
        const count = await api.followCatalogue(ids);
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
