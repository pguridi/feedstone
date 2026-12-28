import { cn } from "cn";
import { type FocusEvent, memo, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Trans, useTranslation } from "react-i18next";
import type { Comment as FeedComment } from "@/api";
import { Button } from "@/components/ui/button";
import { Blocks, spaced } from "./blocks/Blocks";
import { ArticleContext, useArticle } from "./blocks/context";
import { headingLevels } from "./blocks/headings";
import { articleDirection } from "./direction";
import { OwnWords } from "./OwnWords";

/** In pixels: about ten lines, so that the title of the article stays in sight below. */
const SHORT = 280;
/** A comment that is only a little longer is shown whole. */
const LONG = SHORT * 1.3;

/**
 * What a feed says itself about the page of another site, which follows. The label is the app's, and
 * nothing of the feed can leave the frame below it. The feed chose its name, but not its host.
 */
export const Comment = memo(function Comment({ comment: { feed, host, language, blocks } }: { comment: FeedComment }) {
  const { t } = useTranslation();
  const labelId = useId();
  const textId = useId();
  const article = useArticle();
  const context = useMemo(() => ({
    ...article,
    direction: articleDirection(language, ""),
    // The original page is that of the other site.
    hasOriginal: false,
    // The label is above them.
    headings: headingLevels(blocks, 2),
  }), [article, language, blocks]);

  const box = useRef<HTMLElement>(null);
  const shown = useRef<HTMLDivElement>(null);
  const whole = useRef<HTMLDivElement>(null);
  const [isLong, setLong] = useState(false);
  const [isOpen, setOpen] = useState(false);
  const isCut = isLong && !isOpen;

  // Before it is painted, or a long comment would push the article away for a moment.
  useLayoutEffect(() => {
    const measure = () => setLong(whole.current!.offsetHeight > LONG);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(whole.current!);
    return () => observer.disconnect();
  }, []);

  const toggle = () => {
    flushSync(() => setOpen(!isOpen));
    // The end of a long comment is gone, and the reader would be somewhere in the article.
    if (isOpen) box.current!.scrollIntoView({ block: "nearest" });
  };
  const onFocus = ({ target }: FocusEvent) => {
    const end = shown.current!.getBoundingClientRect().bottom;
    if (isCut && target.getBoundingClientRect().bottom > end) setOpen(true);
  };

  return (
    <section ref={box} aria-labelledby={labelId} className="mb-[2.2em] overflow-clip rounded-xl border">
      <OwnWords className="border-b bg-muted px-5 py-3 font-sans text-[13px] leading-normal">
        <h2 id={labelId}>
          <span className="line-clamp-2 font-semibold">
            <Trans i18nKey="reader.comment.from" components={{ source: <bdi>{feed}</bdi> }} />
          </span>{" "}
          <span className="block text-muted-foreground">
            {host === null ? t("reader.comment.private") : (
              <Trans i18nKey="reader.comment.host" values={{ host }} components={{ host: <bdi className="break-all text-foreground" /> }} />
            )}
          </span>
        </h2>
      </OwnWords>
      <div
        ref={shown}
        id={textId}
        lang={language ?? undefined}
        dir={context.direction}
        style={isCut ? { maxHeight: SHORT } : undefined}
        className={cn("px-5 text-[0.94em]", isCut && "overflow-clip [mask-image:linear-gradient(#000_calc(100%-4rem),transparent)]")}
        onFocus={onFocus}
      >
        <div ref={whole} className={cn(spaced, "py-4")}>
          <ArticleContext value={context}><Blocks blocks={blocks} /></ArticleContext>
        </div>
      </div>
      {isLong && (
        <OwnWords className="px-3 pb-2 font-sans">
          <Button variant="ghost" size="sm" aria-expanded={isOpen} aria-controls={textId} onClick={toggle}>
            {t(isOpen ? "reader.comment.showLess" : "reader.comment.showAll")}
          </Button>
        </OwnWords>
      )}
      <OwnWords className="sr-only">{t("reader.comment.end")}</OwnWords>
    </section>
  );
});
