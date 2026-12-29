import type { TFunction } from "i18next";
import { Loader2Icon } from "lucide-react";
import { type ComponentProps, memo, useId, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import { SiteIcon } from "@/components/SiteIcon";
import { Button } from "@/components/ui/button";
import type { ErrorCode, FeedInfo, Replacement } from "../api";
import { dayOf } from "../home/time";
import { useStableAll } from "../hooks/useStable";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";
import { domainOf } from "./address";
import { nameOf, sentences, shorten } from "./name";
import { type Attempt, isLeaving, needsDecision, retryable, stoppedOf, type StoppedWork } from "./useStopped";

/** The rows that are shown before the user wants all. */
const FEW = 5;

type RowActions = {
  retry: (feed: FeedInfo, accept: boolean) => void;
  look: (feed: FeedInfo) => void;
  replace: (feed: FeedInfo, replacement: Replacement) => void;
  remove: (feed: FeedInfo) => void;
};

/**
 * Runs once for a held key and for a double click, because the row below takes the place of one that
 * leaves. While it is busy it keeps the focus, so it is not `disabled`.
 */
function Action({ isOff = false, isBusy = false, onPress, className = "", children, ...props }: {
  isOff?: boolean;
  /** Only shows that it works. Such a button is off too. */
  isBusy?: boolean;
  onPress: () => void;
} & Omit<ComponentProps<typeof Button>, "onClick">) {
  return (
    <Button
      size="sm" variant="outline" aria-disabled={isOff}
      className={`h-auto min-h-7 max-w-full py-0.5 text-[0.8125rem] whitespace-normal shadow-none aria-disabled:opacity-50 ${className}`}
      onKeyDown={ignoreHeldKey} onClick={(event) => event.detail < 2 && !isOff && onPress()} {...props}
    >
      {isBusy && <Loader2Icon aria-hidden className="size-3.5 animate-spin" />}
      {children}
    </Button>
  );
}

function reasonOf(feed: FeedInfo, t: TFunction, language: string): string {
  const known = ["gone", "not_found", "not_a_feed", "refused", "other_feed", "storage", "blocked_address"] as const;
  const why = known.find((code) => code === feed.lastError) ?? "silent";
  // Apart, because the reason is that of the last time, and the first failure can have had another.
  return sentences(
    t(`feeds.stopped.why.${why}`),
    !needsDecision(feed) && t("feeds.stopped.since", { date: dayOf(feed.stopped!.since, language) }),
  );
}

/** What the user can do about a failure, when that is known. */
function adviceFor(code: ErrorCode, t: TFunction): string | undefined {
  const known = (["network", "timeout", "refused", "storage"] as const).find((one) => one === code);
  return known && t(`feeds.stopped.failed.${known}`);
}

/** How the last thing went that the user asked for. */
function newsOf({ busy, isQuiet, problem, found }: Attempt, t: TFunction): string | undefined {
  if (busy) return isQuiet ? undefined : t("feeds.stopped.asking");
  if (!problem) return found === null ? t("feeds.stopped.not_found") : undefined;
  const { work, code } = problem;
  const advice = adviceFor(code, t);
  if (work === "replace") return sentences(t("feeds.stopped.replace_failed"), advice);
  if (advice) return advice;
  if (work === "look") {
    if (code === "blocked_address") return t("feeds.stopped.why.blocked_address");
    // What the site names, not the site.
    return t(code === "not_a_feed" ? "feeds.stopped.unusable" : "feeds.stopped.look_failed");
  }
  return t(code === "other_feed" ? "feeds.stopped.answered" : "feeds.stopped.still");
}

const StoppedRow = memo(function StoppedRow({ feed, attempt, actions }: {
  feed: FeedInfo;
  attempt?: Attempt;
  actions: RowActions;
}) {
  const { t, i18n } = useTranslation();
  const id = useId();
  const title = nameOf(feed, t);
  const host = feed.host ?? domainOf(feed.site);
  const isOther = needsDecision(feed);
  const known = feed.stopped!.replacement;
  const replacement = isOther ? null : (known ?? attempt?.found);
  const busy = attempt?.busy ?? null;
  const action = { isOff: busy !== null, "aria-describedby": id };
  // One button for these, so that it keeps the focus when one takes the place of another.
  const main = isOther
    ? { text: t("feeds.stopped.accept"), work: "retry", run: () => actions.retry(feed, true) }
    : replacement
      ? { text: t("feeds.stopped.replace"), work: "replace", run: () => actions.replace(feed, replacement) }
      : feed.stopped!.canLook && { text: t("feeds.stopped.look"), work: "look", run: () => actions.look(feed) };
  return (
    <li tabIndex={-1} data-id={feed.id} className="group border-t py-1 outline-none">
      <div className="flex items-start gap-3 -mx-3 rounded-md px-3 py-2 outline-ring group-focus-visible:outline-2">
        <SiteIcon file={feed.icon} name={title} size={32} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2.5">
            <span id={id} data-name dir="auto" title={title} className="line-clamp-2 min-w-0 font-medium break-words">{title}</span>
            {host && host !== title && <bdi className="min-w-0 text-xs break-all text-muted-foreground">{host}</bdi>}
          </div>
          <p className="text-[0.8125rem] text-pretty text-muted-foreground">
            {reasonOf(feed, t, i18n.language)}
            {replacement && (
              <>
                {" "}
                {t(known ? "feeds.stopped.in_catalogue" : "feeds.stopped.found")}{" "}
                {/* Two parts, so that no name can hide or turn around whose feed it is. */}
                <span data-replacement className="font-medium break-words text-foreground">
                  <bdi>{shorten(replacement.title)}</bdi>, <bdi className="break-all">{replacement.host}</bdi>
                </span>
              </>
            )}
          </p>
          {replacement && (
            <p id={`${id}-effect`} className="text-[0.8125rem] text-pretty text-muted-foreground">
              {sentences(t("feeds.stopped.replace_effect"), feed.private && t("feeds.stopped.replace_private"))}
            </p>
          )}
          {/* Always there, because screen readers can miss the text of a region that just appeared. */}
          <p role="status" className="text-[0.8125rem] text-pretty">{attempt && newsOf(attempt, t)}</p>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {main && (
              <Action
                {...action} aria-describedby={replacement ? `${id} ${id}-effect` : id} variant={replacement ? "default" : "outline"}
                isBusy={busy === main.work} onPress={main.run}
              >
                {main.text}
              </Action>
            )}
            {!isOther && (
              <Action {...action} isBusy={busy === "retry"} onPress={() => actions.retry(feed, false)}>
                {t("feeds.stopped.retry")}
              </Action>
            )}
            <Action
              aria-describedby={id} variant="ghost" isOff={isLeaving(attempt)} onPress={() => actions.remove(feed)}
              className="ms-auto -me-3 font-normal text-muted-foreground"
            >
              {t("feeds.stopped.remove")}
            </Action>
          </div>
        </div>
      </div>
    </li>
  );
});

/** The feeds that stopped, why, and what can be done. Nothing without any. `onLeave` gets the focus when the last one goes with it. */
export function StoppedFeeds({ feeds, work, onLeave }: { feeds: FeedInfo[]; work: StoppedWork; onLeave: () => void }) {
  const { t } = useTranslation();
  const { attempts, round, retry, look, replace, remove } = work;
  const [showsAll, setShowsAll] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const stopped = stoppedOf(feeds);
  const shown = showsAll ? stopped : stopped.slice(0, FEW);
  const actions = useStableAll<RowActions>({ retry, look, replace, remove });

  /** Where the focus is in here: in a row, or above them without an ID. */
  const focused = useRef<{ id?: string; index: number } | null>(null);
  // What had it went away.
  useLayoutEffect(() => {
    const at = focused.current;
    if (!at || document.activeElement !== document.body) return;
    focused.current = null;
    const rows = [...(list.current?.children ?? [])] as HTMLElement[];
    const row = at.id === undefined ? title.current : (rows.find(({ dataset }) => dataset.id === at.id) ?? rows[at.index] ?? rows.at(-1));
    if (row) row.focus({ preventScroll: true });
    else onLeave();
  });

  if (stopped.length === 0) return null;
  const canRetryAll = round !== null || retryable(stopped).length > 1;
  return (
    <section
      aria-labelledby="stopped-feeds"
      className="rounded-[10px] border px-4 pt-3.5"
      onFocus={({ target }) => {
        const row = target.closest<HTMLElement>("li");
        focused.current = { id: row?.dataset.id, index: row ? [...row.parentElement!.children].indexOf(row) : 0 };
      }}
      onBlur={() => {
        focused.current = null;
      }}
    >
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
        <h2 ref={title} id="stopped-feeds" tabIndex={-1} className="text-[0.9375rem] font-semibold">{t("feeds.stopped.title")}</h2>
        <div className="ms-auto -me-3 flex flex-wrap">
          {/* One button for both, so that it keeps the focus. */}
          {canRetryAll && (
            <Action
              variant="ghost" className="font-normal text-muted-foreground"
              isOff={round?.isStopping} onPress={() => (round ? work.stop() : void work.retryAll())}
            >
              {t(round ? "feeds.stopped.stop" : "feeds.stopped.retry_all")}
            </Action>
          )}
          {stopped.length > 1 && (
            <Action variant="ghost" className="font-normal text-muted-foreground" onPress={() => void work.removeAll()}>
              {t("feeds.stopped.remove_all")}
            </Action>
          )}
        </div>
      </div>
      <p className="text-[0.8125rem] text-pretty text-muted-foreground">{t("feeds.stopped.text")}</p>
      {/* Always there too. */}
      <p id="stopped-round" role="status" className="mt-2 text-[0.8125rem] tabular-nums empty:mt-0">
        {round && (round.isStopping ? t("feeds.stopped.stopping") : t("feeds.progress", { checked: round.checked, total: round.total }))}
      </p>
      {round && (
        <progress
          aria-labelledby="stopped-round" max={round.total} value={round.checked}
          className="mt-1.5 block h-1 w-full appearance-none overflow-clip rounded-full border-0 bg-foreground/9 [&::-webkit-progress-bar]:bg-transparent [&::-webkit-progress-value]:bg-primary"
        />
      )}
      <ul ref={list} aria-labelledby="stopped-feeds" className="mt-3">
        {shown.map((feed) => (
          <StoppedRow key={feed.id} feed={feed} attempt={attempts[feed.id]} actions={actions} />
        ))}
      </ul>
      {stopped.length > shown.length && (
        <div className="border-t py-2">
          <Action
            variant="ghost" className="-ms-3"
            onPress={() => {
              flushSync(() => setShowsAll(true));
              (list.current!.children[FEW] as HTMLElement).focus({ preventScroll: true });
            }}
          >
            {t("feeds.stopped.show_all")}
          </Action>
        </div>
      )}
    </section>
  );
}
