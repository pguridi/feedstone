import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ImportReport } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { useShown } from "../hooks/useShown";

type State = { is: "idle" | "busy" } | { is: "done" | "failed"; text: string };

const sentences = (...parts: (string | false)[]) => parts.filter(Boolean).join(" ");

/**
 * Imports and exports feeds. A large file takes a while, so this lives above the screens, which
 * people can leave meanwhile. `onImported` is told whether the form was there and goes away now.
 */
export function useMoveFeeds(onImported: (isLeaving: boolean) => void) {
  const { t } = useTranslation();
  const api = useApi();
  const [state, setState] = useState<State>({ is: "idle" });
  // What it said is read once.
  const { show, shown } = useShown(() => setState((now) => (now.is === "busy" ? now : { is: "idle" })));

  /** Says how it ended: in its place, or in a message when that is gone. */
  const tell = (is: "done" | "failed", text: string, isGone = shown() === null) => {
    if (isGone) toast[is === "done" ? "success" : "error"](text);
    setState(isGone ? { is: "idle" } : { is, text });
  };

  /** `work` tells how it ended, or nothing when it was cancelled. */
  async function run(work: () => Promise<void>, explain: (error: unknown) => string) {
    if (state.is === "busy") return;
    setState({ is: "busy" });
    try {
      await work();
    } catch (error) {
      tell("failed", explain(error));
    }
    setState((now) => (now.is === "busy" ? { is: "idle" } : now));
  }

  const describe = ({ added, present, skipped }: ImportReport) =>
    sentences(
      added > 0 ? t("feeds.move.added", { count: added }) : t("feeds.move.added_none"),
      present > 0 && t("feeds.move.present", { count: present }),
      skipped > 0 && t("feeds.move.skipped", { count: skipped }),
    );

  return {
    state,
    show,
    importFeeds: () =>
      run(
        async () => {
          const report = await api.importFeeds();
          if (!report) return;
          // Without a new feed the form stays, whatever it is.
          const isLeaving = report.added > 0 && shown() === "leaves";
          if (report.added > 0) onImported(isLeaving);
          tell("done", describe(report), isLeaving || shown() === null);
        },
        (error) => {
          const code = toErrorCode(error);
          if (code === "not_opml") return t("feeds.adding_errors.not_opml");
          return t(code === "too_large" ? "feeds.move.too_large" : "feeds.move.import_failed");
        },
      ),
    exportFeeds: (includePrivate: boolean) =>
      run(
        async () => {
          const report = await api.exportFeeds(includePrivate);
          if (!report) return;
          tell("done", sentences(
            t("feeds.move.exported"),
            report.tooLarge && t("feeds.move.exported_too_large"),
            report.leftOut > 0 && t("feeds.move.left_out", { count: report.leftOut }),
          ));
        },
        (error) => t(toErrorCode(error) === "too_soon" ? "feeds.adding_errors.too_soon" : "feeds.move.export_failed"),
      ),
  };
}

export type MovingFeeds = ReturnType<typeof useMoveFeeds>;
