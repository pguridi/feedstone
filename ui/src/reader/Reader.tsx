import { cn } from "cn";
import { ArrowLeftIcon } from "lucide-react";
import { type ReactNode, useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ArticleView, ErrorCode } from "@/api";
import { useApi } from "@/api/context";
import { Button } from "@/components/ui/button";
import { surfaceStyle } from "./appearance";
import { Article } from "./Article";
import type { ArticleActions } from "./blocks/context";
import { ReadingSettings } from "./ReadingSettings";
import { useReading } from "./useReading";

type Props = {
  articleId: string;
  /** Buttons for the toolbar, between Back and the reading settings. */
  actions?: ReactNode;
  /** Shows Back. Left out where the list stays visible. */
  onBack?: () => void;
};

type Result = { id: string; article?: ArticleView; error?: ErrorCode };

/** One article with its toolbar. It fills its parent and scrolls by itself. */
export function Reader({ articleId, actions, onBack }: Props) {
  const { t } = useTranslation();
  const api = useApi();
  const { reading, change, failed } = useReading();
  const [latest, setLatest] = useState<Result>();
  const [attempt, setAttempt] = useState(0);
  /** Where the link under the pointer goes. */
  const [address, setAddress] = useState<string | null>(null);
  /** The article with a link that could not be opened. */
  const [failedIn, setFailedIn] = useState<string>();
  const surface = useRef<HTMLElement>(null);
  const titleId = useId();

  useEffect(() => {
    let current = true;
    const show = (result: Result) => {
      if (!current) return;
      setLatest(result);
      setAddress(null);
      setFailedIn(undefined);
    };
    api.openArticle(articleId).then(
      (article) => show({ id: articleId, article }),
      (error: ErrorCode) => show({ id: articleId, error }),
    );
    return () => {
      current = false;
    };
  }, [api, articleId, attempt]);

  const result = latest?.id === articleId ? latest : undefined;
  const article = reading && result?.article;
  const error = result?.error;
  const openFailed = failedIn === articleId;

  useEffect(() => {
    if (!article || !surface.current) return;
    surface.current.scrollTop = 0;
    // Opening from a list removes what had the focus. Without this, the keyboard cannot scroll.
    if (document.activeElement === document.body) surface.current.focus({ preventScroll: true });
  }, [article]);

  // The same ones for as long as the article is shown, so that its blocks do not render again.
  const articleActions = useMemo<ArticleActions>(() => {
    const report = (opening: Promise<void>) => {
      setFailedIn(undefined);
      opening.catch(() => setFailedIn(articleId));
    };
    return {
      openLink: (link) => report(api.openLink(articleId, link)),
      openOriginal: () => report(api.openOriginal(articleId)),
      point: setAddress,
    };
  }, [api, articleId]);

  const retry = () => {
    setLatest(undefined);
    setAttempt((n) => n + 1);
  };

  return (
    <section
      ref={surface}
      tabIndex={0}
      aria-labelledby={article && titleId}
      style={reading && surfaceStyle(reading)}
      // Its shared components then use their dark variants too.
      className={cn(reading?.background === "night" && "dark", "group/reader relative flex h-full min-w-0 flex-col overflow-y-auto bg-background text-foreground outline-none")}
    >
      {/* Its line shows that the article has the focus: a frame around everything would be loud. */}
      <div className="sticky top-0 z-10 flex shrink-0 items-center gap-1 border-b border-transparent bg-background px-3 py-2 group-focus-visible/reader:border-ring/60">
        {onBack && (
          <Button variant="ghost" size="sm" onClick={onBack}>
            <ArrowLeftIcon aria-hidden className="rtl:rotate-180" />
            {t("reader.back")}
          </Button>
        )}
        <div className="ms-auto flex items-center gap-1">
          {actions}
          {reading && <ReadingSettings reading={reading} onChange={change} failed={failed} />}
        </div>
      </div>
      {article && (
        <Article article={article} titleId={titleId} reading={reading} actions={articleActions} />
      )}
      {error && <Failure code={error} onRetry={retry} />}
      {!article && !error && (
        <p role="status" className="m-auto animate-in p-8 text-muted-foreground delay-300 fill-mode-both fade-in-0">
          {t("reader.loading")}
        </p>
      )}
      {(openFailed || address) && (
        <div className="pointer-events-none sticky bottom-0 z-10 mt-auto h-0">
          <p
            role={openFailed ? "alert" : undefined}
            className="absolute start-2 bottom-2 max-w-[90%] rounded-md border bg-background px-2 py-1 text-xs break-all shadow-sm"
          >
            {openFailed ? t("reader.openFailed") : address}
          </p>
        </div>
      )}
    </section>
  );
}

const reasons: Partial<Record<ErrorCode, "offline" | "missing">> = {
  network: "offline", timeout: "offline", not_found: "missing",
};

function Failure({ code, onRetry }: { code: ErrorCode; onRetry: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="m-auto grid max-w-sm justify-items-center gap-4 p-8 text-center">
      <p role="alert">{t(`reader.error.${reasons[code] ?? "other"}`)}</p>
      <Button variant="outline" size="sm" onClick={onRetry}>{t("reader.retry")}</Button>
    </div>
  );
}
