import { type ReactNode, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { ImportReport } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";

type State = { is: "idle" | "busy" } | { is: "done" | "failed"; text: string };

/** Brings feeds from a file, and writes them to one. The dialogs for the file are those of the system. */
export function MoveFeeds({ hasFeeds }: { hasFeeds: boolean }) {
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
    [
      added > 0 ? t("feeds.move.added", { count: added }) : t("feeds.move.added_none"),
      present > 0 && t("feeds.move.present", { count: present }),
      skipped > 0 && t("feeds.move.skipped", { count: skipped }),
    ].filter(Boolean).join(" ");

  const onImport = () =>
    run(
      async () => {
        const report = await api.importFeeds();
        return report && describe(report);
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
        if (!report) return null;
        const { leftOut } = report;
        return [t("feeds.move.exported"), leftOut > 0 && t("feeds.move.left_out", { count: leftOut })]
          .filter(Boolean).join(" ");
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
        <label className="-mx-3 mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-2.5 rounded-[7px] px-3 py-2 hover:bg-foreground/4 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring">
          <input
            type="checkbox"
            checked={includePrivate}
            aria-labelledby={`${id}-private`}
            aria-describedby={`${id}-private-text`}
            onChange={(event) => setIncludePrivate(event.target.checked)}
            className="mt-[3px] size-3.5 accent-primary outline-none"
          />
          <span>
            <span id={`${id}-private`} className="font-medium">{t("feeds.move.private")}</span>
            <span id={`${id}-private-text`} className="block text-pretty text-muted-foreground">
              {t("feeds.move.private_text")}
            </span>
          </span>
        </label>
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
