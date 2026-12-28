import { cn } from "cn";
import { CheckIcon, ChevronDownIcon, RssIcon } from "lucide-react";
import { type KeyboardEvent, memo, type MouseEvent, useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { CatalogueFeed } from "../api";
import { shorten } from "../feeds/name";
import type { Language } from "../i18n";
import { letterOf } from "./filter";
import { Look, useLook } from "./Look";

/** What a row can do. It stays the same between renders, or every row would render each time. */
export type RowActions = {
  follow: (feed: CatalogueFeed) => void;
  unfollow: (feed: CatalogueFeed) => void;
  /** Opens the list of a followed feed. */
  open: (followed: string, title: string) => void;
};

/** One feed of the catalogue. `because` says why it is suggested. */
export const FeedRow = memo(function FeedRow({ feed, because, actions }: {
  feed: CatalogueFeed;
  because?: string;
  actions: RowActions;
}) {
  const { t, i18n } = useTranslation();
  const uid = useId();
  const { isOpen, state, ask, toggle } = useLook(feed.id);
  const latest = useRef<HTMLButtonElement>(null);
  const { title, host, followed } = feed;
  const isFollowed = followed !== null;
  const hasLook = isOpen && !isFollowed;
  const name = shorten(title);
  const letter = letterOf(title);

  const onFollow = (event: MouseEvent) => {
    // The second click of two quick ones would take back the first.
    if (event.detail > 1) return;
    if (isFollowed) actions.unfollow(feed);
    else actions.follow(feed);
  };
  /** A key that is held would follow and unfollow in turns. */
  const onFollowKey = (event: KeyboardEvent) => {
    if (event.repeat) event.preventDefault();
  };
  const onRetry = async () => {
    const row = latest.current?.closest("li");
    await ask();
    // The button that was pressed goes away when it worked.
    requestAnimationFrame(() => {
      if (row?.isConnected && document.activeElement === document.body) latest.current?.focus({ preventScroll: true });
    });
  };

  const label = <span id={`${uid}-name`} data-name dir="auto" className="line-clamp-2 break-words">{title}</span>;
  return (
    <li
      // The first of those that "Show more" brings gets the focus.
      tabIndex={-1}
      className={cn("-mx-3 flex items-start gap-3 rounded-[7px] px-3 py-2.5 hover:bg-foreground/4", hasLook && "bg-foreground/4")}
    >
      <span
        aria-hidden
        data-letter
        className="grid size-5 shrink-0 place-items-center rounded-[5px] bg-foreground/7 text-[11px] font-semibold text-muted-foreground"
      >
        {letter ?? <RssIcon className="size-3" />}
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-baseline gap-x-2.5">
          {followed ? (
            <button
              type="button" title={title} onClick={() => actions.open(followed, title)}
              className="min-w-0 cursor-default rounded-sm text-start font-medium hover:underline"
            >
              {label}
            </button>
          ) : (
            <span title={title} className="min-w-0 font-medium">{label}</span>
          )}
          <span className="min-w-0 text-xs break-all text-muted-foreground">{host}</span>
        </div>
        <p className="text-[13px] text-pretty text-muted-foreground">{feed.description[i18n.language as Language]}</p>
        <div className="mt-0.5 flex flex-wrap gap-x-2.5 text-xs text-muted-foreground">
          <span>{t(`discover.languages.${feed.language}`)}</span>
          <span>{t(`discover.rhythm.${feed.rhythm}`)}</span>
          <span>{t(feed.kind === "podcast" ? "discover.podcast" : `discover.${feed.text}`)}</span>
          {!isFollowed && (
            <button
              ref={latest} type="button" onClick={toggle}
              aria-expanded={isOpen} aria-controls={isOpen ? `${uid}-look` : undefined} aria-describedby={`${uid}-name`}
              className="inline-flex cursor-default items-center gap-1 rounded-sm text-primary hover:underline"
            >
              {t("discover.latest")}
              <ChevronDownIcon aria-hidden className={cn("size-3", isOpen && "rotate-180")} />
            </button>
          )}
        </div>
        {hasLook && <Look id={`${uid}-look`} host={host} state={state} onRetry={onRetry} />}
        {because && <p dir="auto" className="mt-0.5 text-xs text-pretty break-words text-muted-foreground">{because}</p>}
      </div>
      {/* One button for both, so that it keeps the focus. */}
      <Button
        size="sm" variant={isFollowed ? "ghost" : "outline"}
        aria-label={t(isFollowed ? "discover.unfollow_named" : "discover.follow_named", { title: name })}
        onClick={onFollow} onKeyDown={onFollowKey}
        className={cn("h-7 text-[13px] shadow-none", isFollowed && "font-normal text-muted-foreground")}
      >
        {isFollowed && <CheckIcon aria-hidden className="size-3.5" />}
        {t(isFollowed ? "discover.following" : "discover.follow")}
      </Button>
    </li>
  );
});
