import { sampleShipped } from "./sample-pictures";
import type { CatalogueFeed, CatalogueTopic, LookEntry, ReadingLanguage, Rhythm, Suggestion, Texts } from "./types";

const topic = (id: string, parent: string | null, en: string, es: string, pt: string): CatalogueTopic =>
  ({ id, parent, name: { en, es, pt } });

export const sampleTopics = [
  topic("programming", null, "Programming", "Programación", "Programação"),
  topic("databases", "programming", "Databases", "Bases de datos", "Bancos de dados"),
  topic("science", null, "Science", "Ciencia", "Ciência"),
  topic("space", "science", "Space", "Espacio", "Espaço"),
  topic("news", null, "News", "Noticias", "Notícias"),
  topic("food", null, "Food", "Cocina", "Culinária"),
];

const about: Record<string, Texts> = {
  programming: {
    en: "How software is made, by people who make it", es: "Cómo se hace el software, contado por quienes lo hacen",
    pt: "Como o software é feito, por quem o faz",
  },
  databases: {
    en: "Indexes, queries and what makes them slow", es: "Índices, consultas y lo que las hace lentas",
    pt: "Índices, consultas e o que as deixa lentas",
  },
  science: { en: "New results from the lab, explained", es: "Nuevos resultados del laboratorio, explicados", pt: "Novos resultados do laboratório, explicados" },
  space: { en: "Rockets, probes and far planets", es: "Cohetes, sondas y planetas lejanos", pt: "Foguetes, sondas e planetas distantes" },
  news: { en: "What happened today, in short", es: "Lo que pasó hoy, en breve", pt: "O que aconteceu hoje, em resumo" },
  food: { en: "Recipes for a small kitchen", es: "Recetas para una cocina pequeña", pt: "Receitas para uma cozinha pequena" },
};

/** The first topic is the main one. */
const feed = (
  id: string, title: string, topics: string[], language: ReadingLanguage, rhythm: Rhythm, changes: Partial<CatalogueFeed> = {},
): CatalogueFeed => ({
  id, title, host: `${id.replaceAll("_", "-")}.example`, description: about[topics[0]!]!, topics, language, country: null,
  kind: "blog", rhythm, text: "whole", firstRun: false, followed: null, icon: null, ...changes,
});

const isPodcast = { kind: "podcast" } as const;
const isNewspaper = { kind: "newspaper", text: "excerpts" } as const;
const isFirst = { firstRun: true } as const;

/** Those that show their letter, one of them without any. */
const letters = ["beaker", "small_samples", "null_pointers"];

/** In the order of their topics. `followed` is worked out by the sample API. */
export const sampleCatalogue = [
  feed("compiler_weekly", "Compiler Weekly", ["programming"], "en", "weekly", { kind: "newsletter", ...isFirst }),
  feed("lowlevel", "Lowlevel Notes", ["programming"], "en", "monthly"),
  feed("null_pointers", "Null Pointers", ["programming"], "en", "rarely"),
  feed("terminal_velocity", "Terminal Velocity", ["programming", "space"], "en", "weekly", isPodcast),
  feed("long_title", `The Journal of ${"Very Carefully Considered and ".repeat(10)}Thoroughly Reviewed Software`, ["programming"], "en", "monthly", { kind: "magazine" }),
  feed("rtl", "مجلة البرمجيات", ["programming"], "en", "weekly"),
  feed("semana_codigo", "Semana del Código", ["programming"], "es", "weekly", isFirst),
  feed("punto_coma", "Punto y Coma", ["programming"], "es", "monthly"),
  feed("codigo_semana", "Código da Semana", ["programming"], "pt", "weekly", isFirst),
  feed("cafe_bytes", "Café com Bytes", ["programming", "food"], "pt", "daily"),
  feed("query_plan", "Query Plan", ["databases"], "en", "weekly", isFirst),
  feed("b_tree", "The B-Tree", ["databases"], "en", "monthly"),
  feed("vacuum_full", "Vacuum Full", ["databases", "programming"], "en", "weekly", { kind: "community", text: "excerpts" }),
  feed("indice_lento", "Índice Lento", ["databases"], "es", "monthly"),
  feed("papo_dados", "Papo de Dados", ["databases"], "pt", "weekly", isPodcast),
  feed("lab_letters", "Lab Letters", ["science"], "en", "daily", { kind: "magazine", ...isFirst }),
  feed("small_samples", "Small Samples", ["science"], "en", "weekly"),
  feed("beaker", "🧪 Beaker", ["science"], "en", "monthly"),
  feed("tide_tables", "Tide Tables", ["science"], "en", "weekly", { kind: "institution", country: "IE" }),
  feed("cartas_laboratorio", "Cartas del Laboratorio", ["science"], "es", "weekly", isFirst),
  feed("microscopio", "El Microscopio", ["science"], "es", "monthly", { kind: "institution", country: "AR" }),
  feed("bancada", "Bancada", ["science"], "pt", "weekly", isFirst),
  feed("orbit_report", "Orbit Report", ["space"], "en", "daily", { ...isNewspaper, ...isFirst }),
  feed("far_side", "The Far Side Survey", ["space", "science"], "en", "monthly"),
  feed("launch_window", "Launch Window", ["space"], "en", "weekly", isPodcast),
  feed("cielo_austral", "Cielo Austral", ["space"], "es", "monthly", { country: "CL" }),
  feed("orbita_baixa", "Órbita Baixa", ["space"], "pt", "weekly", isFirst),
  feed("morning_ledger", "The Morning Ledger", ["news"], "en", "many_daily", { ...isNewspaper, ...isFirst, country: "US" }),
  feed("harbour_times", "Harbour Times", ["news"], "en", "many_daily", { ...isNewspaper, country: "GB" }),
  feed("slow_news", "Slow News", ["news", "science"], "en", "weekly", { kind: "newsletter" }),
  feed("diario_rio", "Diario del Río", ["news"], "es", "many_daily", { ...isNewspaper, ...isFirst, country: "UY" }),
  feed("la_plaza", "La Plaza", ["news"], "es", "daily", { ...isNewspaper, country: "ES" }),
  feed("folha_porto", "Folha do Porto", ["news"], "pt", "many_daily", { ...isNewspaper, ...isFirst, country: "BR" }),
  feed("resumo_dia", "Resumo do Dia", ["news"], "pt", "daily", isPodcast),
  feed("one_pan", "One Pan", ["food"], "en", "weekly", isFirst),
  feed("salt_ledger", "Salt Ledger", ["food", "science"], "en", "monthly"),
  feed("crumb", "Crumb", ["food"], "en", "rarely"),
  feed("olla_lenta", "Olla Lenta", ["food"], "es", "weekly", isFirst),
  feed("sobremesa", "Sobremesa", ["food"], "es", "monthly", isPodcast),
  feed("panela_velha", "Panela Velha", ["food"], "pt", "weekly", isFirst),
].map((feed, i): CatalogueFeed => ({ ...feed, icon: letters.includes(feed.id) ? null : sampleShipped(i) }));

/** The feeds of the catalogue that the sample API follows from the start. */
export const followedAtFirst: Record<string, string> = { query_plan: "query", lowlevel: "lowlevel", cafe_bytes: "cafe" };

/** `because` has IDs of feeds in `sampleFeeds`. */
export const sampleSuggestions: Suggestion[] = [
  { id: "b_tree", because: ["query"] },
  { id: "vacuum_full", because: ["query", "lowlevel"] },
  { id: "compiler_weekly", because: ["lowlevel"] },
  { id: "codigo_semana", because: ["cafe", "lowlevel"] },
  { id: "panela_velha", because: ["cafe"] },
  { id: "indice_lento", because: ["query"] },
];

/** The site of this one does not answer. */
export const silentSite = "crumb";

export const sampleLook = ({ title }: CatalogueFeed): LookEntry[] => [
  { title: `${title}: what changed this week`, published: "2026-12-27T08:00:00Z" },
  { title: "A long walk through a small idea", published: "2026-12-20T08:00:00Z" },
  { title: "Notes without a date", published: null },
  { title: "<b>Not</b> bold", published: "2026-12-06T08:00:00Z" },
  { title: "Where to begin", published: "2026-11-29T08:00:00Z" },
];
