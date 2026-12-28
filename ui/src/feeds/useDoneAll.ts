import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ListId } from "../api";
import { useApi } from "../api/context";
import type { OfferUndo } from "../home/useUndo";

/** Marks all that is in a list as done, says how many that were, and offers to undo it. */
export function useDoneAll(offerUndo: OfferUndo) {
  const api = useApi();
  const { t } = useTranslation();
  return async (list: ListId) => {
    try {
      const { at, count } = await api.doneAll(list);
      if (count === 0) toast(t("feeds.done_all_none"));
      else offerUndo(t("feeds.done_all", { count }), () => api.undoDoneAll(at));
    } catch {
      toast.error(t("home.not_stored"));
    }
  };
}
