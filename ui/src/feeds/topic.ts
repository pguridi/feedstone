import type { TFunction } from "i18next";
import type { FeedInfo } from "../api";
import type { TopicList } from "../topics/list";

/** What "Automatic" is called. While it is in use it says which topics that gives. */
export function automaticName({ topics, topicChoice }: FeedInfo, list: TopicList, t: TFunction): string {
  if (topicChoice.type !== "automatic") return t("feeds.topic.automatic");
  const names = topics.flatMap((id) => list.get(id)?.name ?? []);
  return names.length > 0 ? t("feeds.topic.automatic_now", { topics: names.join(", ") }) : t("feeds.topic.automatic_none");
}

/** What the menu of a feed says about its topic. */
export function topicLabel(feed: FeedInfo, list: TopicList, t: TFunction): string {
  const { topicChoice: choice } = feed;
  const topic = list.size === 0 ? undefined
    : choice.type === "automatic" ? automaticName(feed, list, t)
    : choice.type === "none" ? t("feeds.topic.none")
    : list.get(choice.id)?.name;
  return topic === undefined ? t("feeds.menu.topic") : t("feeds.menu.topic_now", { topic });
}
