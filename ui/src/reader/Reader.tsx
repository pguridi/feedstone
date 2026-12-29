import { cn } from "cn";
import { ArrowLeftIcon } from "lucide-react";
import { type ComponentProps, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import type { ArticleView, ErrorCode } from "@/api";
import { useApi } from "@/api/context";
import { SurfaceContext } from "@/components/surface";
import { Button } from "@/components/ui/button";
import type { ReaderSlot } from "@/layouts/types";
import { useSettings } from "@/settings/context";
import { surfaces } from "./appearance";
import { Article } from "./Article";
import type { ArticleActions, ShowIn } from "./blocks/context";
import { Boundary } from "./Boundary";
import { keepReading } from "./keepReading";
import { Comparison } from "./Comparison";
import { ReadingSettings } from "./ReadingSettings";
import { reasonKey } from "./reasons";
import { useVersions } from "./useVersions";
import { VersionBar } from "./Versions";

type Result = { id: string; article?: ArticleView; error?: ErrorCode };

/** Not when they cannot be compared: an attack can be nested too deep for that. */
function isSame(a: Result, b: Result) {
  try {
    return JSON.stringify(a) === JSON.stringify(b);
  } catch {
    return false;
  }
}

/** One article with its toolbar. It fills its parent and scrolls by itself. */
export function Reader({ articleId, actions, onBack, onOtherText }: ComponentProps<ReaderSlot>) {
  const { t } = useTranslation();
  const api = useApi();
  const { reading, readingFailed, change } = useSettings();
  const [latest, setLatest] = useState<Result>();
  /** The same as `latest`, to compare an answer with before anything is touched. */
  const answered = useRef<Result>(undefined);
  const [attempt, setAttempt] = useState(0);
  /** Asks for the article again, as after a change. */
  const renew = useRef(() => {});
  /** The link with the focus, and the one that shows its address in the corner. */
  const pointed = useRef<{ focus?: ShowIn | null; shown?: ShowIn | null }>({});
  const corner = useRef<HTMLDivElement>(null);
  /** The article with a link that could not be opened. */
  const [failedIn, setFailedIn] = useState<string>();
  const surface = useRef<HTMLElement>(null);
  const toolbar = useRef<HTMLDivElement>(null);
  /** Where the toolbar ends and the text begins. A tall one can be out of view. */
  const edge = useCallback(
    () => Math.max(surface.current!.getBoundingClientRect().top, toolbar.current!.getBoundingClientRect().bottom), [],
  );
  const titleId = useId();

  useEffect(() => {
    let current = true;
    let loading = false;
    let changed = false;
    const show = (result: Result) => {
      const shown = answered.current;
      // An article that is already on the screen is better than an error.
      if (shown?.id === articleId && ((shown.article && result.error) || isSame(shown, result))) return;
      answered.current = result;
      keepReading(surface.current!, edge(), () => flushSync(() => setLatest(result)));
    };
    const load = async (asked: boolean) => {
      changed = true;
      if (loading) return;
      loading = true;
      while (changed) {
        changed = false;
        const result = await api.openArticle(articleId, asked).then(
          (article): Result => ({ id: articleId, article }),
          (error: ErrorCode): Result => ({ id: articleId, error }),
        );
        if (!current) return;
        show(result);
        asked = false;
      }
      loading = false;
    };
    renew.current = () => void load(false);
    void load(true);
    // As when the full page arrives after its excerpt.
    const stops = [api.onArticlesChanged, api.onPicturesChanged].map((listen) => listen(() => void load(false)));
    return () => {
      current = false;
      stops.forEach((stop) => stop());
      pointed.current = {};
      setFailedIn(undefined);
    };
  }, [api, articleId, attempt, edge]);

  const result = latest?.id === articleId ? latest : undefined;
  const article = reading && result?.article;
  const error = result?.error;
  const openFailed = failedIn === articleId;
  const shownId = article && articleId;
  const { view, failed: versionFailed, actions: versions } = useVersions(articleId, result?.article, surface, edge, () => renew.current(), onOtherText);
  const viewId = `${titleId}-view`;
  const versionId = `${titleId}-version`;

  // A focused link stays clear of the toolbar, which has more rows in a narrow window and with a version open.
  // One that would take more than a third of the pane scrolls away with the text.
  useLayoutEffect(() => {
    const [scroller, bar] = [surface.current!, toolbar.current!];
    const observer = new ResizeObserver(() => {
      const height = bar.offsetHeight;
      const isTall = height > scroller.clientHeight / 3;
      bar.style.position = isTall ? "relative" : "";
      scroller.style.scrollPaddingTop = `${(isTall ? 0 : height) + 8}px`;
    });
    observer.observe(bar);
    observer.observe(scroller);
    return () => observer.disconnect();
  }, []);

  // Before it is painted, or a scroll made right after could be undone.
  useLayoutEffect(() => {
    const scroller = surface.current;
    if (!shownId || !scroller) return;
    scroller.scrollTop = 0;
    // Only the scrolling element itself reacts to Space and the arrows. The focus is on something
    // around it when a list went away, which leaves it on the page, or when a layout has a pane.
    if (document.activeElement?.contains(scroller)) scroller.focus({ preventScroll: true });
  }, [shownId]);

  useEffect(() => {
    // A pane that only a script can focus passes it on. Others are stops for the Tab key.
    const passOn = ({ target }: FocusEvent) => {
      const scroller = surface.current;
      if (scroller && target instanceof HTMLElement && target !== scroller && target.tabIndex < 0 && target.contains(scroller)) {
        scroller.focus({ preventScroll: true });
      }
    };
    document.addEventListener("focusin", passOn);
    return () => document.removeEventListener("focusin", passOn);
  }, []);

  // The same ones for as long as the article is shown, so that its blocks do not render again.
  const articleActions = useMemo<ArticleActions>(() => {
    const report = (opening: Promise<void>) => {
      setFailedIn(undefined);
      opening.catch(() => setFailedIn(articleId));
    };
    return {
      openLink: (link, url, version) => report(api.openLink(articleId, link, url, version)),
      openOriginal: () => report(api.openOriginal(articleId)),
      openDiscussion: (source, url) => report(api.openDiscussion(articleId, source, url)),
      point: (by, show, still) => {
        const { focus, shown } = pointed.current;
        if (still && focus && shown === focus) return;
        // When the mouse leaves, the focused link is next. Moving with the keyboard hides the mouse's.
        const next = by === "mouse" ? (show ?? focus) : show;
        pointed.current = { focus: by === "focus" ? show : focus, shown: next };
        if (next === shown) return;
        shown?.(null);
        next?.(corner.current);
      },
      keepPlace: (element, resize, box = element) => {
        const scroller = surface.current!;
        const before = box.getBoundingClientRect();
        if (element.getBoundingClientRect().top >= edge() && before.bottom > edge()) return resize();
        // Read before: when the page gets shorter, the browser itself moves a place near its end.
        const place = scroller.scrollTop;
        flushSync(resize);
        scroller.scrollTop = place + box.getBoundingClientRect().height - before.height;
      },
      versions,
    };
  }, [api, articleId, edge, versions]);

  const retry = () => {
    answered.current = undefined;
    setLatest(undefined);
    setAttempt((n) => n + 1);
  };

  const colours = surfaces[reading?.background ?? "auto"];

  return (
    <SurfaceContext value={colours}>
      <section
        ref={surface}
        tabIndex={0}
        aria-labelledby={article && (!view ? titleId : view.kind === "old" ? `${viewId} ${versionId}` : viewId)}
        style={colours.style}
        // The scroll padding keeps a focused link clear of its address, as the one above does of the toolbar.
        // `keepPlace` replaces overflow-anchor, which WebKit may lack.
        className={cn(colours.className, "group/reader @container relative flex h-full min-w-0 flex-col scroll-pb-12 overflow-y-auto bg-background [overflow-anchor:none] text-foreground outline-none")}
      >
        {/* Its line shows that the article has the focus: a frame around everything would be loud. */}
        <div ref={toolbar} className="@container sticky top-0 z-10 flex shrink-0 flex-wrap items-center gap-1 border-b border-transparent bg-background px-3 py-2 group-focus-visible/reader:border-ring/60">
          {onBack && (
            <Button variant="ghost" size="sm" onClick={onBack}>
              <ArrowLeftIcon aria-hidden className="rtl:rotate-180" />
              {t("reader.back")}
            </Button>
          )}
          <div className="ms-auto flex flex-wrap items-center justify-end gap-1">
            {!view && actions}
            {reading && <ReadingSettings reading={reading} onChange={(reader) => change({ reader })} failed={readingFailed} />}
          </div>
          {view && <VersionBar view={view} waits={!!result?.article?.history.waiting} titleId={viewId} onCompare={versions.compare} onStep={versions.step} onClose={versions.close} />}
        </div>
        {article && (
          <>
            {/* It stays below a version, with all that was opened and loaded in it. */}
            <div hidden={view !== null} className="contents">
              <Boundary
                content={article}
                fallback={<Failure code="storage" onRetry={retry} onOpenOriginal={article.url ? articleActions.openOriginal : undefined} />}
              >
                <Article article={article} titleId={titleId} reading={reading} actions={articleActions} />
              </Boundary>
            </div>
            {view && (
              <Boundary content={view.article} fallback={<p role="alert" className="m-auto p-8">{t("versions.failed")}</p>}>
                {view.kind === "old" ? (
                  <Article key={view.article.version} article={view.article} titleId={versionId} reading={reading} actions={articleActions} />
                ) : (
                  <Comparison view={view} reading={reading} actions={articleActions} />
                )}
              </Boundary>
            )}
            <div className="pointer-events-none sticky bottom-0 z-10 h-0">
              <div ref={corner} className="absolute start-2 bottom-2 flex max-w-[90%] flex-col items-start gap-1 text-xs *:rounded-md *:border *:bg-background *:px-2 *:py-1 *:shadow-sm">
                {openFailed && <p role="alert" className="order-first">{t("reader.openFailed")}</p>}
                {versionFailed && <p role="alert" className="order-first">{t("versions.failed")}</p>}
              </div>
            </div>
          </>
        )}
        {error && <Failure code={error} onRetry={retry} />}
        {!article && !error && (
          <p role="status" className="m-auto animate-in p-8 text-muted-foreground delay-300 fill-mode-both fade-in-0">
            {t("reader.loading")}
          </p>
        )}
      </section>
    </SurfaceContext>
  );
}

function Failure({ code, onRetry, onOpenOriginal }: { code: ErrorCode; onRetry: () => void; onOpenOriginal?: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="m-auto grid max-w-sm justify-items-center gap-4 p-8 text-center">
      <p role="alert">{t(reasonKey(code))}</p>
      <div className="flex flex-wrap justify-center gap-2">
        <Button variant="outline" size="sm" wraps onClick={onRetry}>{t("reader.retry")}</Button>
        {onOpenOriginal && (
          <Button variant="outline" size="sm" wraps onClick={onOpenOriginal}>{t("reader.openOriginal")}</Button>
        )}
      </div>
    </div>
  );
}
