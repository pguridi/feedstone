import { expect, test } from "vitest";
import type { Catalogue, CatalogueFeed } from "../api";
import { sampleCatalogue, sampleTopics } from "../api/sample-catalogue";
import { find, indexCatalogue, inLanguages, inTopic, letterOf } from "./filter";

const index = (feeds: CatalogueFeed[] = sampleCatalogue) => indexCatalogue({ topics: sampleTopics, feeds, suggestions: [] } satisfies Catalogue, "Pódcast");
const ids = (entries: ReturnType<typeof index>) => entries.map(({ feed }) => feed.id);
const like = (changes: Partial<CatalogueFeed>): CatalogueFeed => ({ ...sampleCatalogue[0]!, ...changes });

test("a search takes no notice of accents and capitals, on either side", () => {
  expect(ids(find(index(), "INDICE"))).toContain("indice_lento");
  expect(ids(find(index(), "órbit"))).toEqual(expect.arrayContaining(["orbit_report", "orbita_baixa"]));
});

test("every word has to be somewhere, in any order and place", () => {
  expect(ids(find(index(), "  lento   indice "))).toEqual(["indice_lento"]);
  // One word is in the name, the other in the address.
  expect(ids(find(index(), "tables tide-tables.example"))).toEqual(["tide_tables"]);
  expect(find(index(), "indice rockets")).toEqual([]);
});

test("a word is found only at the start of a word", () => {
  const feeds = [
    like({ id: "news", title: "Noticias de Historia", description: { en: "", es: "", pt: "" } }),
    like({ id: "ai", title: "IA-hoje: self-hosting", host: "www.ia.example", description: { en: "", es: "", pt: "" } }),
  ];
  expect(ids(find(index(feeds), "ia"))).toEqual(["ai"]);
  for (const word of ["hoje", "hosting", "self-hosting", "ia.example", "-host", "ho"]) expect(ids(find(index(feeds), word))).toEqual(["ai"]);
  for (const word of ["osting", "elf-hosting", "a.example"]) expect(find(index(feeds), word)).toEqual([]);
});

test("a search looks at the descriptions in all languages", () => {
  for (const word of ["rockets", "cohetes", "foguetes"]) expect(ids(find(index(), word))).toContain("orbit_report");
});

test("a search looks at the names of topics, also of the one above", () => {
  const feeds = [like({ id: "one", topics: ["space"], description: { en: "", es: "", pt: "" } })];
  for (const word of ["espacio", "ciência"]) expect(ids(find(index(feeds), word))).toEqual(["one"]);
  expect(find(index(feeds), "programming")).toEqual([]);
});

test("a search finds podcasts by the word that their rows show", () => {
  const feeds = [like({ id: "heard", kind: "podcast" }), like({ id: "read", kind: "blog" })];
  for (const word of ["podcast", "PÓDC"]) expect(ids(find(index(feeds), word))).toEqual(["heard"]);
});

test("signs in a search are only text", () => {
  for (const text of [".*", "(", "\\", "%", "[a-z]"]) expect(find(index(), text)).toEqual([]);
});

test("a topic has the feeds of those below it, each once", () => {
  // The first one says "databases" and "programming", and the one above follows from the first anyway.
  const feeds = [like({ id: "both", topics: ["databases", "programming"] }), like({ id: "below", topics: ["databases"] }), like({ id: "above" })];
  expect(ids(inTopic(index(feeds), "programming"))).toEqual(["both", "below", "above"]);
  expect(ids(inTopic(index(feeds), "databases"))).toEqual(["both", "below"]);
});

test("a feed is also under its other topics and those above them", () => {
  const entries = index([like({ topics: ["programming", "space"] })]);
  for (const topic of ["programming", "space", "science"]) expect(inTopic(entries, topic)).toHaveLength(1);
  expect(inTopic(entries, "food")).toEqual([]);
});

test("only the chosen languages are left", () => {
  expect(new Set(inLanguages(index(), ["es", "pt"]).map(({ feed }) => feed.language))).toEqual(new Set(["es", "pt"]));
  expect(inLanguages(index(), [])).toEqual([]);
});

test.each([
  ["Órbita Baixa", "Ó"], ["o\u0301rbita", "Ó"], ["4chan", "4"], ["«Le Monde»", "L"], ["🧪 Beaker", "B"], ["日本", "日"],
  ["مجلة", "م"], ["ßeta", "ß"], ["🧪", null], ["", null],
])("the letter of %j is %j", (name, letter) => {
  expect(letterOf(name)).toBe(letter);
});
