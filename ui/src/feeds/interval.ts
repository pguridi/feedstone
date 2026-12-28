import type { TFunction } from "i18next";
import type { FeedInfo, Interval } from "../api";

/** Such as "Every 30 minutes". From an hour on, to the nearest half hour. */
function every(minutes: number, t: TFunction): string {
  const rounded = minutes < 60 ? Math.round(minutes) : Math.round(minutes / 30) * 30;
  if (rounded === 60) return t("settings.interval.h1");
  return rounded < 60
    ? t("feeds.every_minutes", { count: rounded })
    : t("feeds.every_hours", { count: rounded / 60 });
}

/** For text that goes on inside a sentence. */
const inside = (text: string, language: string) => text.charAt(0).toLocaleLowerCase(language) + text.slice(1);

/**
 * The names of the choices "As in the app" and "Automatic". The one in use says what automatic
 * does for this feed now. `ofApp` is the interval of the app, when it is known.
 */
export function choiceNames(feed: FeedInfo, ofApp: Interval | undefined, t: TFunction, language: string) {
  const now = t("feeds.menu.automatic_now", { every: inside(every(feed.checkedEvery, t), language) });
  const nameOf = (interval: Interval, isInUse: boolean) =>
    interval === "automatic" && isInUse ? now : t(`settings.interval.${interval}`);
  return {
    asApp: ofApp
      ? t("feeds.menu.as_app_now", { every: inside(nameOf(ofApp, feed.interval === null), language) })
      : t("feeds.menu.as_app"),
    automatic: nameOf("automatic", feed.interval === "automatic"),
  };
}
