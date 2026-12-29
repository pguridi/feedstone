import { createContext, useContext, useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { CatalogueTopic } from "../api";
import type { Language } from "../i18n";

/** A topic with its name in the language of the app. */
export type NamedTopic = { id: string; parent: string | null; name: string };

/** The topics by their ID, in the order of the list. One that is not there is unknown to this version. */
export type TopicList = ReadonlyMap<string, NamedTopic>;

/** For all who show the name of a topic. Empty until the topics are known. */
export const TopicListContext = createContext<TopicList>(new Map());

export const useTopicList = () => useContext(TopicListContext);

/** Makes the list for the context. */
export function useNamedTopics(all: CatalogueTopic[] | undefined): TopicList {
  const { i18n } = useTranslation();
  const language = i18n.language as Language;
  return useMemo(() => new Map(all?.map(({ id, parent, name }) => [id, { id, parent, name: name[language] }])), [all, language]);
}
