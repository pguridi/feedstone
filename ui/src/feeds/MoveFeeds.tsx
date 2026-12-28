import { type ReactNode, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckRow } from "@/components/CheckRow";
import { Button } from "@/components/ui/button";
import type { ImportReport } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";

type State = { is: "idle" | "busy" } | { is: "done" | "failed"; text: string };

const sentences = (...parts: (string | false)[]) => parts.filter(Boolean).join(" ");

/** Brings feeds from a file, and writes them to one. The dialogs for the file are those of the system. */
export function MoveFeeds({ hasFeeds, onImported }: {
  hasFeeds: boolean;
  /** Tells what an import added, in the place of this, which goes away then. */
  onImported?: (text: string) => void;
}) {
  const { t } = useTranslation();
  const api = useApi();
  const id = useId();
  const [state, setState] = useState<State>({ is: "idle" });
  const [includePrivate, setIncludePrivate] = useState(false);

  /** Shows what `work` answers, or nothing when it was cancelled. */
  async function run(work: () => Promise<string | null>, explain: (error: unknown) => string) {
    if (state.is === "busy") return;
    setState({ is: "busy" });
    try {
      const text = await work();
      setState(text === null ? { is: "idle" } : { is: "done", text });
    } catch (error) {
      setState({ is: "failed", text: explain(error) });
    }
  }

  const describe = ({ added, present, skipped }: ImportReport) =>
    sentences(
      added > 0 ? t("feeds.move.added", { count: added }) : t("feeds.move.added_none"),
      present > 0 && t("feeds.move.present", { count: present }),
      skipped > 0 && t("feeds.move.skipped", { count: skipped }),
    );

  const onImport = () =>
    run(
      async () => {
        const report = await api.importFeeds();
        if (!report) return null;
        const text = describe(report);
        if (!onImported || report.added === 0) return text;
        onImported(text);
        return null;
      },
      (error) => {
        const code = toErrorCode(error);
        if (code === "not_opml") return t("feeds.adding_errors.not_opml");
        return t(code === "too_large" ? "feeds.move.too_large" : "feeds.move.import_failed");
      },
    );

  const onExport = () =>
    run(
      async () => {
        const report = await api.exportFeeds(includePrivate);
        return report && sentences(
          t("feeds.move.exported"),
          report.leftOut > 0 && t("feeds.move.left_out", { count: report.leftOut }),
        );
      },
      () => t("feeds.move.export_failed"),
    );

  const button = (text: ReactNode, onClick: () => Promise<void>) => (
    // It keeps the focus while it is busy, so it is not `disabled`.
    <Button
      size="sm" variant="outline" aria-disabled={state.is === "busy"} className="aria-disabled:opacity-50"
      onClick={() => void onClick()}
    >
      {text}
    </Button>
  );

  return (
    <section role="group" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`} className="text-[15px] font-semibold">{t("feeds.move.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">{t("feeds.move.text")}</p>
      {hasFeeds && (
        <div className="mt-2">
          <CheckRow
            name={t("feeds.move.private")}
            text={t("feeds.move.private_text")}
            checked={includePrivate}
            onChange={setIncludePrivate}
          />
        </div>
      )}
      <div className="mt-3 flex gap-2">
        {button(t("feeds.move.import"), onImport)}
        {hasFeeds && button(t("feeds.move.export"), onExport)}
      </div>
      {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="mt-3 text-pretty">{state.is === "done" && state.text}</p>
      {state.is === "failed" && <p role="alert" className="text-pretty text-destructive">{state.text}</p>}
    </section>
  );
}
