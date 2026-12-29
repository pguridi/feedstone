import { type ReactNode, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckRow } from "@/components/CheckRow";
import { Button } from "@/components/ui/button";
import type { MovingFeeds } from "./useMoveFeeds";

/** Brings feeds from a file, and writes them to one. The dialogs for the file are those of the system. */
export function MoveFeeds({ moving, hasFeeds, isLeaving = false }: {
  moving: MovingFeeds;
  hasFeeds: boolean;
  /** Whether this goes away once a feed was added, so that a message has to tell it. */
  isLeaving?: boolean;
}) {
  const { t } = useTranslation();
  const id = useId();
  const { state, show, importFeeds, exportFeeds } = moving;
  const [includePrivate, setIncludePrivate] = useState(false);
  useEffect(() => show(isLeaving ? "leaves" : "stays"), [show, isLeaving]);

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
      <h2 id={`${id}-title`} className="text-[0.9375rem] font-semibold">
        {t(hasFeeds ? "feeds.move.title" : "feeds.move.import_title")}
      </h2>
      <p className="mt-1 text-pretty text-muted-foreground">{t(hasFeeds ? "feeds.move.text" : "feeds.move.import_text")}</p>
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
        {button(t("feeds.move.import"), importFeeds)}
        {hasFeeds && button(t("feeds.move.export"), () => exportFeeds(includePrivate))}
      </div>
      {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="mt-3 text-pretty">{state.is === "done" && state.text}</p>
      {state.is === "failed" && <p role="alert" className="text-pretty text-destructive">{state.text}</p>}
    </section>
  );
}
