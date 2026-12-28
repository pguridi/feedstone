import { LockIcon, TriangleAlertIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { FeedInfo } from "../api";
import { toErrorCode } from "../api/errors";
import { dayOf } from "../home/time";
import { domainOf } from "./address";
import { nameOf } from "./name";

/** Making one is slow, and a list may need many. */
const times = new Map<string, Intl.DateTimeFormat>();

/** A server can ask for 24 hours at most, so the day of the week is enough. */
function pauseEnd(until: string | null, language: string): string | null {
  const time = Date.parse(until ?? "");
  if (Number.isNaN(time)) return null;
  let format = times.get(language);
  if (!format) {
    format = new Intl.DateTimeFormat(language, { weekday: "long", hour: "numeric", minute: "2-digit" });
    times.set(language, format);
  }
  return format.format(time);
}

/** What stands below the name of a feed: its site or, when it fails without one, its host, how often it is checked when that was chosen for it, and what is wrong with it or since when it does not work. */
export function FeedDetails({ feed }: { feed: FeedInfo }) {
  const { t, i18n } = useTranslation();
  const { interval, pausedUntil, lastError, stopped } = feed;
  const domain = domainOf(feed.site) ?? (lastError && feed.host);
  const site = domain !== nameOf(feed, t) && domain;
  // What is usual or holds for all feeds says nothing here.
  const every = interval && interval !== "automatic" && t(`settings.interval.${interval}`);
  const time = pauseEnd(pausedUntil, i18n.language);
  const problem = stopped
    ? t("feeds.stopped.row", { date: dayOf(stopped.since, i18n.language) })
    : lastError && t(`feeds.failing_errors.${toErrorCode(lastError)}`);
  // Exports leave both out.
  const isPrivate = feed.atHome ? t("feeds.at_home") : feed.private && t("feeds.menu.private");
  return (
    <>
      {(site || every || isPrivate || time) && (
        <p className="flex flex-wrap gap-x-2.5 text-xs text-muted-foreground">
          {site && <bdi className="max-w-full truncate">{site}</bdi>}
          {every && <bdi>{every}</bdi>}
          {isPrivate && (
            <bdi className="flex items-center gap-1"><LockIcon aria-hidden className="size-3" />{isPrivate}</bdi>
          )}
          {time && <bdi>{t("feeds.paused", { time })}</bdi>}
        </p>
      )}
      {problem && (
        <p dir={i18n.dir()} className="mt-1 flex gap-1.5 text-xs text-pretty text-muted-foreground">
          <TriangleAlertIcon aria-hidden className="mt-0.5 size-3 shrink-0" />
          {problem}
        </p>
      )}
    </>
  );
}
