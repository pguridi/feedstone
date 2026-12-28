import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ImportReport } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { useShown } from "../home/useShown";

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

  /** Shows what `work` answers, or nothing when it was cancelled. */
  async function run(work: () => Promise<string | null>, explain: (error: unknown) => string) {
    if (state.is === "busy") return;
    setState({ is: "busy" });
    try {
      const text = await work();
      if (text !== null && shown() === null) toast.success(text);
      setState(text === null || shown() === null ? { is: "idle" } : { is: "done", text });
    } catch (error) {
      const text = explain(error);
      if (shown() === null) toast.error(text);
      setState(shown() === null ? { is: "idle" } : { is: "failed", text });
    }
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
          if (!report) return null;
          const text = describe(report);
          if (report.added === 0) return text;
          const isLeaving = shown() === "leaves";
          onImported(isLeaving);
          if (!isLeaving) return text;
          toast.success(text);
          return null;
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
          return report && sentences(
            t("feeds.move.exported"),
            report.leftOut > 0 && t("feeds.move.left_out", { count: report.leftOut }),
          );
        },
        () => t("feeds.move.export_failed"),
      ),
  };
}

export type MovingFeeds = ReturnType<typeof useMoveFeeds>;
