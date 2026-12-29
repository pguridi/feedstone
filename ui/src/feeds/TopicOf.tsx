import { useTranslation } from "react-i18next";
import { PickDialog } from "@/components/PickDialog";
import type { FeedInfo, FeedTopic } from "../api";
import { useTopicList } from "../topics/list";
import { shortName } from "./name";
import { automaticName } from "./topic";

const idOf = (topic: FeedTopic) => (topic.type === "topic" ? `topic ${topic.id}` : topic.type);

/** Asks what a feed is about. */
export function TopicOf({ feed, onChoose, ...dialog }: {
  feed: FeedInfo;
  onChoose: (topic: FeedTopic) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  const list = useTopicList();
  const above = (parent: string | null) => (parent === null ? [] : (list.get(parent)?.name ?? []));
  const choices: { topic: FeedTopic; path: string[] }[] = [
    { topic: { type: "automatic" }, path: [automaticName(feed, list, t)] },
    { topic: { type: "none" }, path: [t("feeds.topic.none")] },
    ...[...list.values()].map(({ id, parent, name }) => ({ topic: { type: "topic" as const, id }, path: [above(parent), name].flat() })),
  ];
  return (
    <PickDialog
      title={t("feeds.topic.title", { title: shortName(feed, t) })}
      placeholder={t("feeds.topic.placeholder")}
      empty={t("feeds.topic.empty")}
      picks={choices.map(({ topic, path }) => ({ id: idOf(topic), path }))}
      current={idOf(feed.topicChoice)}
      onPick={(id) => onChoose(choices.find(({ topic }) => idOf(topic) === id)!.topic)}
      {...dialog}
    />
  );
}
