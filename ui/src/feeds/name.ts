import type { TFunction } from "i18next";
import type { FeedInfo } from "../api";
import { domainOf } from "./address";

/** What to call a feed. Without a title it is the domain, because a full address can hold a secret. */
export const nameOf = ({ title, site }: FeedInfo, t: TFunction): string =>
  title.trim() || domainOf(site) || t("feeds.no_name");

/** A name that leaves room for the rest of a message. */
export const shorten = (name: string): string => {
  const letters = [...name];
  return letters.length > 60 ? `${letters.slice(0, 60).join("")}…` : name;
};

export const shortName = (feed: FeedInfo, t: TFunction): string => shorten(nameOf(feed, t));

/** One message of those parts that are there. */
export const sentences = (...parts: (string | false | undefined)[]): string => parts.filter(Boolean).join(" ");
