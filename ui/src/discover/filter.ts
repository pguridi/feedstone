import type { Catalogue, CatalogueFeed, ReadingLanguage } from "../api";
import { plain } from "@/components/search";

/** A feed with what is looked for in it, worked out once. */
export type Entry = {
  feed: CatalogueFeed;
  /** Its topics and those above them. */
  topics: ReadonlySet<string>;
  /** Everything that a search looks through, `marked`. */
  text: string;
};

/** Without case and accents, and with a space before each word, so that a word is found only at its start. */
const marked = (text: string) => plain(text).toLowerCase().replace(/[\p{L}\p{N}]+/gu, " $&");

export function indexCatalogue({ topics, feeds }: Catalogue): Entry[] {
  const known = new Map(topics.map((topic) => [topic.id, topic]));
  return feeds.map((feed) => {
    const own = new Set(feed.topics.flatMap((id) => [id, known.get(id)?.parent ?? id]));
    const names = [...own].flatMap((id) => Object.values(known.get(id)?.name ?? {}));
    return { feed, topics: own, text: marked([feed.title, feed.host, ...Object.values(feed.description), ...names].join("\n")) };
  });
}

/** Those that have every word, or words that begin with it. */
export function find(entries: Entry[], text: string): Entry[] {
  const words = text.split(/\s+/).filter(Boolean).map(marked);
  return entries.filter((entry) => words.every((word) => entry.text.includes(word)));
}

export const inLanguages = (entries: Entry[], languages: ReadingLanguage[]) =>
  entries.filter(({ feed }) => languages.includes(feed.language));

export const inTopic = (entries: Entry[], topic: string) => entries.filter(({ topics }) => topics.has(topic));

/** The first letter or digit of a name, or null when it has none. */
export function letterOf(name: string): string | null {
  const letter = /[\p{L}\p{N}]/u.exec(name.normalize("NFC"))?.[0];
  if (!letter) return null;
  const capital = letter.toUpperCase();
  // "ß" would become two.
  return [...capital].length === 1 ? capital : letter;
}
