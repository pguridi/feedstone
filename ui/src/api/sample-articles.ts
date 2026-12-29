import type { Block, BlockKind, Cell, Comment, FeedInfo, Inline, Missing, PageError } from "./types";
import type { Versions } from "./sample-versions";

// Invented articles that try to break the layout. All addresses are reserved for examples.

export type SampleArticle = {
  id: string;
  feed: string;
  title: string;
  authors: string[];
  date: string;
  updated?: string;
  language: string;
  tags: string[];
  isExcerpt?: boolean;
  discussion?: string;
  points?: number;
  /** Another feed that has it too. */
  also?: { feed: string; discussion?: string; points?: number };
  /** What that feed says itself about it. */
  comment?: Comment;
  /** The sound of an episode, and how many seconds it has. */
  episode?: { seconds: number };
  /** Why its page is not shown, and what is missing without it. */
  without?: { pageError: PageError; missing: Missing };
  /** Its small picture in lists. */
  thumbnail: string | null;
  /** Whether it is saved from the start. */
  saved?: boolean;
  /** All its texts, when it has several. Those of the shown one are also `title` and `blocks`. */
  versions?: Versions;
  blocks: Block[];
};

/** The name of a small copy, as Rust gives it. Whoever shows one draws it: the samples have no files. */
const sampleFile = (kind: "a" | "b", number: number) => number.toString(16).padStart(64, kind);

export const sampleFeed = (id: string, title: string, changes: Partial<FeedInfo> = {}): FeedInfo => ({
  id, title, ownTitle: title, named: false, site: `https://${id}.example/`, important: false, private: false, atHome: false, host: null,
  fullPage: false, canLoadPages: true, interval: null, checkedEvery: 30, pausedUntil: null, lastError: null,
  stopped: null, icon: null,
  ...changes,
});

const feeds: FeedInfo[] = [
  sampleFeed("query", "Query Plan", { site: "https://query-plan.example/", important: true }),
  sampleFeed("lowlevel", "Lowlevel Notes", { important: true, interval: "h3" }),
  sampleFeed("desk", "Desk Software", { lastError: "timeout" }),
  sampleFeed("cuaderno", "Cuaderno de Código", { important: true, canLoadPages: false }),
  sampleFeed("faro", "El Faro Técnico", { named: true, ownTitle: "Faro" }),
  sampleFeed("cafe", "Café com Bytes", { important: true, fullPage: true }),
  sampleFeed("oficina", "Oficina Digital", { private: true }),
  sampleFeed("daftar", "دفتر البرمجة"),
  sampleFeed("old_tree", "Old Tree", {
    host: "old-tree.example", lastError: "gone",
    stopped: {
      since: "2026-11-02T08:00:00Z", canLook: true,
      replacement: { title: "The B-Tree", host: "b-tree.example", link: "https://b-tree.example/feed" },
    },
  }),
  sampleFeed("paper_boats", "Paper Boats", {
    host: "paper-boats.example", lastError: "not_found",
    stopped: { since: "2026-10-19T08:00:00Z", canLook: true, replacement: null },
  }),
  sampleFeed("molino", "El Molino", {
    host: "molino.example", lastError: "other_feed",
    stopped: { since: "2026-09-30T08:00:00Z", canLook: true, replacement: null },
  }),
];

/** Each with an icon, except one. */
export const sampleFeeds = feeds.map((feed, i): FeedInfo => ({
  ...feed, icon: feed.id === "oficina" ? null : sampleFile("a", i),
}));

type Text = string | Inline | (string | Inline)[];
const inline = (text: Text): Inline[] =>
  (Array.isArray(text) ? text : [text]).map((part) => (typeof part === "string" ? { Text: part } : part));
const strong = (text: string): Inline => ({ Strong: inline(text) });
const em = (text: string): Inline => ({ Emphasis: inline(text) });
export const code = (text: string): Inline => ({ Code: text });
export const link = (url: string, text: Text): Inline => ({ Link: { url, text: inline(text) } });

// `number` gives the real ID.
const block = (kind: BlockKind): Block => ({ id: 0, kind });
export const p = (...text: (string | Inline)[]) => block({ Paragraph: { text: inline(text) } });
export const h = (level: number, text: Text) => block({ Heading: { level, text: inline(text) } });
const list = (ordered: boolean, ...items: (string | Block[])[]) =>
  block({ List: { ordered, items: items.map((item) => (typeof item === "string" ? [p(item)] : item)) } });
const quote = (...blocks: Block[]) => block({ Quote: { blocks } });
export const pre = (language: string | null, text: string) => block({ Code: { language, text } });
export const image = (src: string, alt: string, caption: Text = []) =>
  block({ Image: { src, alt, caption: inline(caption) } });
const table = (header: string[], ...rows: Text[][]) => {
  const cells = (row: Text[], isHeader: boolean): Cell[] =>
    row.map((text) => ({ header: isHeader, text: inline(text) }));
  return block({ Table: { rows: [cells(header, true), ...rows.map((row) => cells(row, false))] } });
};

/** Calls `visit` on every object inside a value, in reading order. */
export function walk(value: unknown, visit: (object: Record<string, unknown>) => void) {
  if (typeof value !== "object" || value === null) return;
  if (!Array.isArray(value)) visit(value as Record<string, unknown>);
  for (const inner of Object.values(value)) walk(inner, visit);
}

/** Gives each block its position, counting nested blocks in reading order. */
export function number(blocks: Block[]): Block[] {
  let next = 0;
  walk(blocks, (object) => {
    if ("kind" in object) object.id = next++;
  });
  return blocks;
}

const START = Date.UTC(2026, 11, 27, 9, 30);
export const hoursAgo = (hours: number) => new Date(START - hours * 3_600_000).toISOString();

type Seed = Pick<SampleArticle, "feed" | "title" | "tags" | "blocks"> &
  Partial<Pick<SampleArticle, "authors" | "isExcerpt" | "also" | "comment" | "without" | "episode">> & { updatedHoursAgo?: number };

const english: Seed[] = [
  {
    feed: "lowlevel", title: "Cancellation safety in async Rust, explained with a broken queue",
    authors: ["Ines Holt"], tags: ["Rust", "async"], updatedHoursAgo: 0.5,
    blocks: [
      p("The bug report was short: about one job in ten thousand never ran. ", strong("No error, no retry"), ", nothing in the logs."),
      h(2, "Where the job went"),
      p("When one branch of ", code("select!"), " finishes, the other is dropped. If it had already taken a job, the job goes with it."),
      pre("rust", "tokio::select! {\n    job = queue.pop() => run(job).await,\n    _ = shutdown.recv() => return,\n}\n\n// One very long line, to see how the reader scrolls sideways instead of making the whole page wider than the window it is in."),
      p("The ", link("https://docs.example/select", ["documentation of ", code("select!")]), " says so, but only ", em("in passing"), ". It is ", link("https://docs.example/select", "worth reading twice"), ", and so is ", link("https://blog.example/ownership", "this post about ownership"), "."),
      h(3, "The fix"),
      list(true, "Decide which step owns the job at every moment.", [p("Make sure that owner cannot be dropped:"), list(false, "spawn the work, or", "keep the job in the queue until it is finished.")]),
      block("Divider"),
      block({ Collapsible: { summary: inline("The full test"), blocks: [p("It runs for a minute."), pre("rust", "#[tokio::test]\nasync fn no_job_is_lost() {}")] } }),
    ],
  },
  {
    feed: "query", title: "What we learned moving 4 TB of Postgres to logical replication",
    authors: ["Tomas Reed", "Aiko Mori"], tags: ["Databases", "Postgres"],
    also: { feed: "desk", discussion: "https://news.example/item?id=1", points: 321 },
    comment: {
      feed: "Desk Software", host: "desk.example", language: "en", icon: sampleFile("a", 2), blocks: number([
        quote(p("The disk filled up with write-ahead log.")),
        p("It always does. We wrote about ", link("https://desk.example/full-disk", "our own full disk"), " two years ago, and the advice is the same: watch the slot."),
      ]),
    },
    blocks: [
      p("We moved in one weekend, after three months of preparation."),
      table(["Step", "Size", "Time", "What went wrong", "What we would change"],
        ["First copy", "4.1 TB", "19 h", "The disk filled up with write-ahead log", "Watch the slot, not only the disk"],
        ["Catching up", "310 GB", "6 h", "One table had no primary key", [code("REPLICA IDENTITY FULL"), " for that table only"]],
        ["Switching over", "none", "42 s", "Nothing", "Nothing"]),
      image("https://images.example/replication-lag.png", "A line falling from six hours to zero", ["Replication lag during the weekend. Source: ", link("https://query-plan.example/data", "our own numbers")]),
      image("https://images.example/disk.webp", "Disk use over time"),
      quote(p("The best migration is the one nobody notices."), p("Someone who noticed")),
    ],
  },
  { feed: "query", title: "A visual guide to B-tree page splits", tags: ["Databases"], authors: ["Aiko Mori"], blocks: [
    p("A page holds a few hundred keys. When it is full, the database cuts it in two and tells the parent."),
    image("https://images.example/split-1.png", "A full page", "Before"), image("https://images.example/split-2.png", "Two half-full pages", "After"),
    p("With n keys and a page of size m, the tree is about log", { Sub: inline("m") }, "(n) levels deep: four levels hold 10", { Sup: inline("9") }, " keys."),
  ] },
  { feed: "lowlevel", title: `${"A title that never seems to end, because its author wanted to mention every detail of the experiment, ".repeat(3)}and then some`, tags: ["Writing"], blocks: [p("The text itself is short.")] },
  { feed: "desk", title: "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft and other names for a variable", tags: ["Naming"], blocks: [p("https://long.example/", "a".repeat(300))] },
  { feed: "desk", title: "Why <img src=x onerror=alert(1)> is a fine title", tags: ["Security", "<b>bold</b>"], authors: ["<script>alert(1)</script>"], blocks: [
    p("Nothing here should run: <img src=x onerror=alert(1)>"), pre("html", "<script>alert(document.cookie)</script>"),
    p("A link in the text that is not a link: javascript:alert(1)"),
  ] },
  { feed: "desk", title: "Tauri plugins from scratch: a menu bar timer", tags: ["Rust", "macOS"], blocks: [
    p("A timer is the smallest useful thing that lives in the menu bar."), block({ Video: { src: { YouTube: { id: "aaaaaaaaaaa" } } } }), block({ Video: { src: { File: { src: "https://media.example/timer.mp4" } } } }),
  ] },
  { feed: "desk", title: "Episode 112: why local-first is hard to sync", tags: ["Local-first", "Podcast"], episode: { seconds: 3723 }, blocks: [p("An hour about clocks, conflicts and patience."), block({ Audio: {} })] },
  { feed: "query", title: "Small models are good enough for classification", tags: ["AI"], isExcerpt: true, without: { pageError: "network", missing: "article" }, blocks: [p("We compared five models on ten thousand titles. The smallest was right almost as often as the largest…")] },
  { feed: "lowlevel", title: "Reading a flame graph without guessing", tags: ["Performance"], without: { pageError: "timeout", missing: "update" }, blocks: [p("Width is time, height is depth, and colour means nothing."), p("Start from the widest box that is yours.")] },
  { feed: "lowlevel", title: "The cache line you share by accident", tags: ["Performance", "CPU"], blocks: [p("Two counters, two threads, one cache line: eight times slower."), pre("c", "struct {\n  _Alignas(64) long a;\n  _Alignas(64) long b;\n};")] },
  { feed: "query", title: "Your index is not used, and that is fine", tags: ["Databases", "SQL"], blocks: [p("For a table that fits in a few pages, reading all of it is faster.")] },
  { feed: "desk", title: "Notes on designing for one user", tags: ["Design"], blocks: [p("You can skip the settings page."), p("You cannot skip the undo button.")] },
  { feed: "desk", title: "OK", tags: [], blocks: [p("A very short title.", "LineBreak", "And a line break.")] },
];

const spanish: Seed[] = [
  { feed: "cuaderno", title: "Cómo depurar una consulta lenta sin perder la tarde", authors: ["Lucía Ferreyra"], tags: ["Bases de datos", "SQL"], blocks: [
    p("Antes de tocar un índice, conviene mirar ", strong("el plan completo"), "."), pre("sql", "EXPLAIN (ANALYZE, BUFFERS)\nTABLE pedidos;"),
    h(2, "Tres preguntas"), list(true, "¿Cuántas filas se leen?", "¿Cuántas se descartan?", "¿La estimación se parece a la realidad?"),
    p("El ", link("https://cuaderno.example/planes", "artículo anterior"), " explica cómo leer cada nodo."),
  ] },
  { feed: "cuaderno", title: "Qué cambia en WebKit este otoño", tags: ["Web"], updatedHoursAgo: 3, blocks: [p("Menos prefijos, mejores tipografías y un inspector más rápido."), table(["Función", "Estado"], ["Consultas de contenedor", "Disponible"], ["Posición de anclas", "En pruebas"])] },
  { feed: "cuaderno", title: "Una introducción amable a los tipos algebraicos", authors: ["Bruno Paz"], tags: ["Tipos"], blocks: [p("Un tipo suma dice «esto o aquello»; un tipo producto dice «esto y aquello».")] },
  { feed: "cuaderno", title: "Dejé de usar microservicios y no pasó nada", tags: ["Arquitectura"], blocks: [quote(p("Si dos servicios se despliegan siempre juntos, son uno solo.")), p("Volvimos a un único proceso en dos semanas.")] },
  { feed: "cuaderno", title: "Pruebas que fallan por la razón correcta", tags: ["Pruebas"], blocks: [p("Una prueba que nunca falló no demostró nada todavía.")] },
  { feed: "cuaderno", title: "El orden alfabético no existe", authors: ["Lucía Ferreyra"], tags: ["Unicode"], blocks: [p("La eñe va después de la ene, salvo cuando no: depende del idioma y del año.")] },
  { feed: "faro", title: "El teclado que armé en un fin de semana largo", tags: ["Hardware"], without: { pageError: "unusable", missing: "pictures" }, blocks: [image("https://images.example/teclado.jpg", "Un teclado sin tapa", "Faltan dos teclas, y no aparecen."), p("La parte difícil fue elegir la fuente de las teclas.")] },
  { feed: "faro", title: "Energía solar en el balcón: seis meses de datos", tags: ["Energía"], blocks: [table(["Mes", "kWh"], ["Mayo", "31,4"], ["Junio", "27,9"], ["Julio", "29,2"])] },
  { feed: "faro", title: "Guía breve para respaldar tus fotos", tags: ["Copias"], isExcerpt: true, blocks: [p("Tres copias, dos medios distintos, una fuera de casa. El resto del artículo está en el sitio original…")] },
  { feed: "faro", title: "Los satélites que ya nadie controla", tags: ["Espacio"], blocks: [p("Siguen en órbita, transmiten de vez en cuando y nadie les contesta.")] },
  { feed: "faro", title: "¿Cuánto pesa realmente una página web?", tags: ["Web", "Rendimiento"], blocks: [p("Medimos cien portadas. La mediana supera los dos megabytes.")] },
  { feed: "faro", title: "Reparar en lugar de reemplazar", tags: ["Reparación"], blocks: [p("Un destornillador, paciencia y un manual de 1998.")] },
  { feed: "faro", title: "Un reloj que solo muestra los minutos", tags: ["Diseño"], blocks: [p("La hora, dice su autora, ya la sabes.")] },
  { feed: "faro", title: "Notas sobre el silencio en las interfaces", tags: ["Diseño"], blocks: [p("Cada aviso le quita fuerza al siguiente.")] },
];

const portuguese: Seed[] = [
  { feed: "cafe", title: "Medindo latência do jeito certo", authors: ["Davi Nogueira"], tags: ["Desempenho"], blocks: [
    p("A média esconde o problema. Olhe o ", code("p99"), " e, depois, o pior caso."), h(2, "O que medir"),
    list(false, "O tempo até o primeiro byte", "O tempo até a tela ficar útil", [p("O que o usuário percebe, que é "), quote(p("quase sempre outra coisa"))]),
    pre("python", "def p99(tempos):\n    return sorted(tempos)[int(len(tempos) * 0.99)]"),
  ] },
  { feed: "cafe", title: "SQLite em produção: três anos depois", authors: ["Marina Campos"], tags: ["Bancos de dados"], updatedHoursAgo: 2, blocks: [p("Um arquivo, um processo, nenhuma chamada de madrugada."), image("https://images.example/sqlite.png", "Um gráfico quase plano", "Leituras por segundo")] },
  { feed: "cafe", title: "Por que a sua fila precisa de um limite", tags: ["Arquitetura"], without: { pageError: "unusable", missing: "page" }, blocks: [p("Uma fila sem limite só adia a queda, e a torna maior.")] },
  { feed: "cafe", title: "Um compilador em quinhentas linhas", tags: ["Compiladores"], blocks: [pre("rust", "enum Expr {\n    Num(i64),\n    Soma(Box<Expr>, Box<Expr>),\n}"), p("O resto são detalhes, e os detalhes são o trabalho.")] },
  { feed: "cafe", title: "Não confie no relógio da máquina", tags: ["Sistemas"], blocks: [p("Ele anda para trás mais vezes do que você imagina.")] },
  { feed: "cafe", title: "Lendo código dos outros sem sofrer", tags: ["Carreira"], isExcerpt: true, blocks: [p("Comece pelos testes, siga pelos nomes e deixe os comentários para o fim…")] },
  { feed: "oficina", title: "Impressão 3D para quem só quer consertar a gaveta", tags: ["Impressão 3D"], blocks: [p("A peça custou oito centavos e quatro tentativas."), image("https://images.example/gaveta.jpg", "Um trilho de gaveta impresso")] },
  { feed: "oficina", title: "Como escolher um monitor sem enlouquecer", tags: ["Hardware"], blocks: [table(["Tamanho", "Resolução", "Vale a pena?"], ["24 pol.", "1080p", "Para começar"], ["27 pol.", "4K", "Sim"])] },
  { feed: "oficina", title: "Rádio amador em 2026: ainda vale?", tags: ["Rádio"], blocks: [p("Vale, principalmente quando a internet cai.")] },
  { feed: "oficina", title: "A luminária que acorda com o sol", tags: ["Automação"], blocks: [p("Um sensor, um relé e muita fita isolante."), block({ Video: { src: { Link: { url: "https://video.example/luminaria" } } } })] },
  { feed: "oficina", title: "Cinco atalhos que uso todo dia", tags: ["Produtividade"], blocks: [list(true, "Buscar", "Voltar", "Desfazer", "Refazer", "Fechar tudo")] },
  { feed: "oficina", title: "O disco velho ainda serve", tags: ["Reaproveitar"], blocks: [p("Serve para cópias de segurança, desde que não seja a única.")] },
  { feed: "oficina", title: "Ferramentas que eu compraria de novo", tags: ["Ferramentas"], blocks: [p("Só duas, e nenhuma tem bateria.")] },
  { feed: "oficina", title: "Aprendendo a soldar aos sessenta", tags: ["Eletrônica"], blocks: [p("Minha mãe queimou menos dedos do que eu.")] },
];

const arabic: Seed[] = [
  { feed: "daftar", title: "كيف تعمل فهارس قواعد البيانات من الداخل", authors: ["سلمى حداد"], tags: ["قواعد البيانات", "SQL"], blocks: [
    p("الفهرس نسخة مرتبة من جزء من الجدول، تسمح لقاعدة البيانات بالوصول إلى الصف دون قراءة كل شيء."),
    h(2, "متى يكون الفهرس مفيدًا؟"), list(false, "عندما تبحث عن صفوف قليلة", "عندما تحتاج إلى النتائج مرتبة"),
    p("الأمر ", code("EXPLAIN"), " يوضح ما يحدث فعلًا."), pre("sql", "EXPLAIN TABLE users;"),
  ] },
  { feed: "daftar", title: "تجربتي مع Rust بعد عام كامل", tags: ["Rust"], blocks: [p("المترجم صارم في البداية، ثم يصبح زميلًا يراجع عملك.")] },
];

const pools: [string, Seed[]][] = [["en", english], ["es", spanish], ["pt", portuguese], ["ar", arabic]];

/** Mixed by language, a little further apart each time, over about ten days. */
export const sampleArticles: SampleArticle[] = pools.flatMap(([language, seeds], pool) =>
  seeds.map(({ updatedHoursAgo, authors = [], blocks, ...seed }, i) => ({
    ...seed,
    id: `${language}-${i + 1}`,
    language,
    authors,
    date: hoursAgo(1 + i * i * 1.3 + pool * 0.4),
    ...(updatedHoursAgo !== undefined && { updated: hoursAgo(updatedHoursAgo) }),
    // The first ones of each language are talked about, one without points.
    ...(i < 2 && { discussion: `https://talk.example/${language}-${i + 1}` }),
    ...(i < 1 && { points: 1234 }),
    // Each has a picture, except one.
    thumbnail: language === "en" && i === 1 ? null : sampleFile("b", pool * 100 + i),
    blocks: number(blocks),
  })),
);
