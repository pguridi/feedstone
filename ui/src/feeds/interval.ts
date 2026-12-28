import type { TFunction } from "i18next";
import type { Interval } from "../api";
import { fixedIntervals, minutesOf } from "../settings/interval";

/** Such as "Every 30 minutes". From an hour on, to the nearest half hour. */
function every(minutes: number, t: TFunction): string {
  const rounded = minutes < 60 ? Math.round(minutes) : Math.round(minutes / 30) * 30;
  const name = fixedIntervals.find((interval) => minutesOf[interval] === rounded);
  if (name) return t(`settings.interval.${name}`);
  const count = rounded < 60 ? rounded : rounded / 60;
  return t(rounded < 60 ? "feeds.every_minutes" : "feeds.every_hours", { count });
}

/** How often a feed is checked. `chosen` is its own interval or else that of the app, when known. */
export function intervalText(chosen: Interval | undefined, checkedEvery: number, t: TFunction) {
  // The minutes come from the store, after the choice.
  if (chosen && chosen !== "automatic") return t(`settings.interval.${chosen}`);
  const text = every(checkedEvery, t);
  return chosen ? t("feeds.automatic", { every: text }) : text;
}
