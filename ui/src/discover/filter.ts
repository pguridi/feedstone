import type { Catalogue, CatalogueFeed, ReadingLanguage } from "../api";
import { plain } from "@/components/search";

/** A feed with what is looked for in it, worked out once. */
export type Entry = {
  feed: CatalogueFeed;
  /** Its topics and those above them. */
  topics: ReadonlySet<string>;
  /** Everything that a search looks through. */
  text: string;
};

const simple = (text: string) => plain(text).toLowerCase();

export function indexCatalogue({ topics, feeds }: Catalogue): Entry[] {
  const known = new Map(topics.map((topic) => [topic.id, topic]));
  return feeds.map((feed) => {
    const own = new Set(feed.topics.flatMap((id) => [id, known.get(id)?.parent ?? id]));
    const names = [...own].flatMap((id) => Object.values(known.get(id)?.name ?? {}));
    return { feed, topics: own, text: simple([feed.title, feed.host, ...Object.values(feed.description), ...names].join("\n")) };
  });
}

/** Those that have every word somewhere. */
export function find(entries: Entry[], text: string): Entry[] {
  const words = simple(text).split(/\s+/).filter(Boolean);
  return entries.filter((entry) => words.every((word) => entry.text.includes(word)));
}

export const inLanguages = (entries: Entry[], languages: ReadingLanguage[]) =>
  entries.filter(({ feed }) => languages.includes(feed.language));

export const inTopic = (entries: Entry[], topic: string) => entries.filter(({ topics }) => topics.has(topic));

/** How many feeds each topic has, with those of the topics below it. */
export function countTopics(entries: Entry[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const { topics } of entries) for (const topic of topics) counts.set(topic, (counts.get(topic) ?? 0) + 1);
  return counts;
}

/** The first letter or digit of a name, or null when it has none. */
export function letterOf(name: string): string | null {
  const letter = /[\p{L}\p{N}]/u.exec(name.normalize("NFC"))?.[0];
  if (!letter) return null;
  const capital = letter.toUpperCase();
  // "ß" would become two.
  return [...capital].length === 1 ? capital : letter;
}
