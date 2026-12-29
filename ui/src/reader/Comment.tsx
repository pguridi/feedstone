import { cn } from "cn";
import { type FocusEvent, memo, type MouseEvent, useCallback, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Trans, useTranslation } from "react-i18next";
import type { Comment as FeedComment } from "@/api";
import { SiteIcon } from "@/components/SiteIcon";
import { Button } from "@/components/ui/button";
import { Blocks, spaced } from "./blocks/Blocks";
import { ArticleContext, useArticle } from "./blocks/context";
import { headingLevels } from "./blocks/headings";
import { articleDirection } from "./direction";
import { OwnWords } from "./OwnWords";

/** In pixels: about ten lines, or less in a small window, so that the title of the article stays in sight below. */
const shortHeight = () => Math.min(280, window.innerHeight * 0.35);
/** A comment that is only this much longer is shown whole. */
const LONGER = 1.3;
/** The last pixels of a comment that is cut, where it fades out. */
const FADE = 64;

/**
 * What a feed says itself about the page of another site, which follows. The label is the app's, and
 * nothing of the feed can leave the frame below it. The feed chose its name, but not its host.
 */
export const Comment = memo(function Comment({ comment: { feed, host, language, blocks, icon } }: { comment: FeedComment }) {
  const { t } = useTranslation();
  const labelId = useId();
  const textId = useId();
  const article = useArticle();
  const { keepPlace } = article;

  const box = useRef<HTMLElement>(null);
  const shown = useRef<HTMLDivElement>(null);
  const whole = useRef<HTMLDivElement>(null);
  /** Not left to CSS, or the box would change its height before its place is kept. */
  const [short, setShort] = useState(shortHeight);
  const text = useMemo(() => <Blocks blocks={blocks} />, [blocks]);
  const [isLong, setLong] = useState(false);
  const [isOpen, setOpen] = useState(false);
  const isCut = isLong && !isOpen;

  const measure = useCallback(() => {
    setShort(shortHeight());
    setLong(whole.current!.offsetHeight > shortHeight() * LONGER);
  }, []);

  const context = useMemo(() => ({
    ...article,
    direction: articleDirection(language, ""),
    // The original page is that of the other site.
    hasOriginal: false,
    // The label is above them.
    headings: headingLevels(blocks, 2),
    keepPlace: (element: Element, resize: () => void) => keepPlace(element, () => {
      flushSync(resize);
      // In the same step, because it can change the height of the box again.
      measure();
    }, box.current!),
  }), [article, language, blocks, keepPlace, measure]);

  // Before it is painted, or a long comment would push the article away for a moment.
  useLayoutEffect(() => {
    measure();
    const measureAgain = () => keepPlace(box.current!, measure);
    const observer = new ResizeObserver(measureAgain);
    observer.observe(whole.current!);
    window.addEventListener("resize", measureAgain);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measureAgain);
    };
  }, [keepPlace, measure]);

  const toggle = () => {
    flushSync(() => setOpen(!isOpen));
    // The end of a long comment is gone, and the reader would be somewhere in the article.
    if (isOpen) box.current!.scrollIntoView({ block: "nearest" });
  };
  const onFocus = ({ target }: FocusEvent) => {
    const end = shown.current!.getBoundingClientRect().bottom - FADE;
    if (isCut && target.getBoundingClientRect().bottom > end) setOpen(true);
  };
  const onClick = ({ target }: MouseEvent) => {
    // What the user opens in it can make it long, and must not be cut at once.
    if (target instanceof Element && target.closest("summary")) setOpen(true);
  };

  return (
    <section ref={box} aria-labelledby={labelId} className="mb-[2.2em] overflow-clip rounded-xl border">
      <OwnWords className="flex gap-3 border-b bg-muted px-5 py-3 font-sans text-[13px] leading-normal">
        <SiteIcon file={icon} name={feed} size={32} />
        <h2 id={labelId} className="min-w-0 flex-1">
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
        style={isCut ? { maxHeight: short, maskImage: `linear-gradient(#000 calc(100% - ${FADE}px), transparent)` } : undefined}
        className={cn("px-5 text-[0.94em]", isCut && "overflow-clip")}
        onFocus={onFocus}
        onClick={onClick}
      >
        <div ref={whole} className={cn(spaced, "py-4")}>
          <ArticleContext value={context}>{text}</ArticleContext>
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
