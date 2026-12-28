import { TriangleAlertIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { FeedInfo } from "../api";
import { toErrorCode } from "../api/errors";
import { useSettings } from "../settings/context";
import { domainOf } from "./address";
import { intervalText } from "./interval";
import { nameOf } from "./name";

/** A server can ask for 24 hours at most, so the day of the week is enough. */
function pauseEnd(until: string | null, language: string): string | null {
  const time = Date.parse(until ?? "");
  if (Number.isNaN(time)) return null;
  return new Intl.DateTimeFormat(language, { weekday: "short", hour: "numeric", minute: "2-digit" }).format(time);
}

/** What stands below the name of a feed: its site, how often it is checked, and what is wrong with it. */
export function FeedDetails({ feed }: { feed: FeedInfo }) {
  const { t, i18n } = useTranslation();
  const { settings } = useSettings();
  const { interval, checkedEvery, pausedUntil, lastError } = feed;
  const domain = domainOf(feed.site);
  const time = pauseEnd(pausedUntil, i18n.language);
  return (
    <>
      <p className="flex flex-wrap gap-x-2.5 text-xs text-muted-foreground">
        {domain && domain !== nameOf(feed, t) && <bdi className="max-w-full truncate">{domain}</bdi>}
        <bdi>{intervalText(interval ?? settings?.interval, checkedEvery, t, i18n.language)}</bdi>
        {time && <bdi>{t("feeds.paused", { time })}</bdi>}
      </p>
      {lastError && (
        <p dir={i18n.dir()} className="mt-1 flex gap-1.5 text-xs text-pretty text-muted-foreground">
          <TriangleAlertIcon aria-hidden className="mt-0.5 size-3 shrink-0" />
          {t(`feeds.failing_errors.${toErrorCode(lastError)}`)}
        </p>
      )}
    </>
  );
}
