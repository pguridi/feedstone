import type { TFunction } from "i18next";
import type { Interval } from "../api";

const minutesOf = { m15: 15, m30: 30, h1: 60, h3: 180, h12: 720, h24: 1440 } as const satisfies Record<
  Exclude<Interval, "automatic">,
  number
>;
type Fixed = keyof typeof minutesOf;
const fixed = Object.keys(minutesOf) as Fixed[];

/** Every choice, in the order in which they are offered. */
export const intervals: Interval[] = ["automatic", ...fixed];

/** Such as "Every 30 minutes". From an hour on, to the nearest half hour. */
function every(minutes: number, t: TFunction, language: string): string {
  const rounded = minutes < 60 ? Math.round(minutes) : Math.round(minutes / 30) * 30;
  const name = fixed.find((interval) => minutesOf[interval] === rounded);
  if (name) return t(`settings.interval.${name}`);
  const count = rounded < 60 ? rounded : rounded / 60;
  const value = new Intl.NumberFormat(language).format(count);
  return t(rounded < 60 ? "feeds.every_minutes" : "feeds.every_hours", { count, value });
}

/** How often a feed is checked. `chosen` is its own interval or else that of the app, when known. */
export function intervalText(chosen: Interval | undefined, checkedEvery: number, t: TFunction, language: string) {
  // The minutes come from the store, after the choice.
  if (chosen && chosen !== "automatic") return t(`settings.interval.${chosen}`);
  const text = every(checkedEvery, t, language);
  return chosen ? t("feeds.automatic", { every: text }) : text;
}
