import { type SampleArticle, code, h, hoursAgo, image, link, number, p, pre } from "./sample-articles";
import type { ArticleHistory, Block, VersionInfo } from "./types";

/** One text of an article. */
export type SampleText = {
  /** For the shown one, the ID that it has once another one takes its place. */
  id: string;
  title: string;
  seenAt: string;
  source: VersionInfo["source"];
  isRead: boolean;
  /** Counts what was opened since the start, for the order. */
  opened?: number;
  isSaved: boolean;
  blocks: Block[];
};

export type Versions = { texts: SampleText[]; shown: string };

const text = (id: string, title: string, seenHoursAgo: number, blocks: Block[], changes: Partial<SampleText> = {}): SampleText => ({
  id, title, seenAt: hoursAgo(seenHoursAgo), source: "feed", isRead: false, isSaved: false, blocks: number(blocks), ...changes,
});

/** An article that shows one of its texts. */
const article = (
  about: Pick<SampleArticle, "id" | "feed" | "language" | "tags"> & Partial<SampleArticle>, shown: string, texts: SampleText[],
): SampleArticle => {
  const { title, blocks } = texts.find(({ id }) => id === shown)!;
  return { authors: [], date: texts[0]!.seenAt, thumbnail: null, title, blocks, ...about, versions: { texts, shown } };
};

const evening = [
  p("The light was built in 1911, after the third wreck on the same rocks in one winter."),
  p("Its keepers climbed the stairs at sunset, cleaned the glass, and wound the clockwork that turned the lamp."),
  p("They wrote the weather in a book. The book is still there, and so is the clockwork."),
  p("Since 1974 the lamp has turned by itself, and nobody sleeps in the tower."),
];
const guide = "https://harbour.example/guide";
const board = (blocks: Block[]) => structuredClone([...evening, ...blocks]);

/** All that the reader has to show about versions. Not in `sampleArticles`, because one is saved. */
export const versionedArticles: SampleArticle[] = [
  article({ id: "versions-four", feed: "desk", language: "en", authors: ["Nora Quill"], tags: ["Harbour"] }, "four-4", [
    text("four-1", "Harbour light to close", 30, board([
      p("The council will close the light on 1 March. It would cost 40,000 to repair the roof."),
      p("A visit is free on Sundays. The ", link("https://old-harbour.example/guide", "guide to the harbour"), " has the hours."),
      image("https://images.example/light-old.png", "The tower in fog", "The tower last winter"),
      pre("text", "light(4s)\ndark(8s)"),
    ]), { isRead: true }),
    text("four-2", "Harbour light to close", 26, board([
      p("The council will close the light on 1 March. It would cost 45,000 to repair the roof."),
      p("A visit is free on Sundays. The ", link("https://old-harbour.example/guide", "guide to the harbour"), " has the hours."),
      image("https://images.example/light-old.png", "The tower in fog", "The tower last winter"),
      pre("text", "light(4s)\ndark(8s)"),
    ])),
    text("four-3", "Harbour light may stay open", 9, board([
      p("The council may close the light in spring. It would cost 45,000 to repair the roof."),
      p("A visit is free on Sundays. The ", link(guide, "guide to the harbour"), " has the hours."),
      image("https://images.example/light.png", "The tower at noon", "The tower this week"),
      pre("text", "light(4s)\ndark(8s)"),
    ]), { isRead: true }),
    text("four-4", "Harbour light stays open", 2, board([
      h(2, "What changes"),
      p("The council will not close the light. It would cost 45,000 to repair the roof, and a donor pays half."),
      p("A visit is free on Sundays. The ", link(guide, "guide to the harbour"), " has the hours."),
      image("https://images.example/light.png", "The tower at noon", "The tower this week"),
      pre("text", "light(4s)\n    dark(8s)"),
      p("Tags in a text are text: <b>", code("<script>alert(1)</script>"), "</b>"),
    ])),
  ]),
  article({ id: "versions-saved", feed: "cuaderno", language: "es", tags: ["Pan"], saved: true }, "saved-1", [
    text("saved-1", "Una receta de pan para principiantes", 50, [
      p("Mezcla 500 gramos de harina con 350 de agua y 10 de sal."),
      p("Deja reposar la masa toda la noche. No hace falta amasar."),
      p("Hornea 40 minutos a 230 grados, los primeros 20 con tapa."),
    ], { isRead: true, isSaved: true }),
    text("saved-2", "Una receta de pan para principiantes", 6, [
      p("Mezcla 500 gramos de harina con 375 de agua y 10 de sal."),
      p("Deja reposar la masa toda la noche. No hace falta amasar."),
      p("Hornea 45 minutos a 230 grados, los primeros 25 con tapa."),
    ]),
  ]),
  article({ id: "versions-cut", feed: "cafe", language: "pt", tags: ["Bibliotecas"] }, "cut-1", [
    text("cut-1", "A biblioteca que empresta ferramentas", 40, [
      p("Na terceira prateleira há furadeiras, serras e uma máquina de costura de 1962."),
      p("Quem tem o cartão da biblioteca leva uma ferramenta por semana, sem pagar nada."),
      p("O orçamento do ano que vem ainda não foi aprovado, disse a diretora."),
    ], { source: "page", isRead: true }),
    text("cut-2", "A biblioteca que empresta ferramentas", 5, [
      p("Quem tem o cartão da biblioteca leva uma ferramenta por semana."),
    ], { source: "page" }),
  ]),
  article({ id: "versions-other", feed: "query", language: "en", tags: ["Weather"] }, "other-2", [
    text("other-1", "Storm expected tonight", 20, [
      p("Ferries are cancelled from six. Schools near the shore stay shut tomorrow."),
      p("Bring in whatever the wind could carry."),
    ], { isRead: true }),
    text("other-2", "What the morning looked like", 3, [
      p("Two trees fell on Mill Road, and nobody was hurt."),
      p("Trains run again since nine, with short delays."),
    ]),
  ]),
];

/** The same as Rust tells: see `Texts::history` in core. `isSaved` is whether the article is saved. */
export function historyOf({ texts, shown }: Versions, isSaved = false): ArticleHistory {
  const now = texts.find(({ id }) => id === shown)!;
  const newest = (found: SampleText[]) => found.toSorted((a, b) => a.seenAt.localeCompare(b.seenAt)).at(-1);
  const waiting = newest(texts.filter(({ seenAt }) => seenAt > now.seenAt));
  const earlier = texts.filter(({ seenAt }) => seenAt < now.seenAt);
  const lastOpened = Math.max(...earlier.map(({ opened = 0 }) => opened));
  const known = earlier.filter(({ isRead, opened = 0 }) => isRead && opened === lastOpened);
  const compared = waiting ?? newest(known) ?? newest(earlier);
  return {
    count: texts.length > 1 ? texts.length : 0,
    updatedAt: earlier.length > 0 ? now.seenAt : null,
    compareWith: compared?.id ?? null,
    waiting: waiting ? { id: waiting.id, seenAt: waiting.seenAt, why: isSaved ? "saved" : "short" } : null,
  };
}

/** Whether the second text has less than half of the first one. */
export const isCut = (whole: SampleText, other: SampleText) =>
  JSON.stringify(other.blocks).length * 2 < JSON.stringify(whole.blocks).length;

/** The newest first. */
export function versionsOf(versions: Versions): VersionInfo[] {
  const { texts, shown } = versions;
  if (texts.length < 2) return [];
  const newest = historyOf(versions).waiting?.id ?? shown;
  const first = texts.map(({ seenAt }) => seenAt).sort()[0];
  return texts
    .toSorted((a, b) => b.seenAt.localeCompare(a.seenAt))
    .map(({ id, seenAt, source, isRead, isSaved }) => ({
      id: id === shown ? null : id, seenAt, source, isNewest: id === newest, isFirst: seenAt === first, isRead, isSaved,
    }));
}

/** What an article without versions has. */
export const singleText = ({ id, title, date, blocks }: SampleArticle): Versions => ({
  texts: [{ id, title, seenAt: date, source: "feed", isRead: false, isSaved: false, blocks }], shown: id,
});
