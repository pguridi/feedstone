import type { ArticleSource, ArticleView, Block, BlockKind, Cell, Comment, Episode, Inline, PageError, VideoRef } from "@/api";

// The types promise all of this, but an article can be stored by one version and read by another.
// One bad value must cost no more than itself.

type Fields = Record<string, unknown>;

const fields = (value: unknown): Fields => (typeof value === "object" && value !== null ? (value as Fields) : {});
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const string = (value: unknown) => (typeof value === "string" ? value : "");
const optional = (value: unknown) => (typeof value === "string" ? value : null);
const strings = (value: unknown) => list(value).filter((item) => typeof item === "string");
const date = (value: unknown) => (typeof value === "string" && !Number.isNaN(Date.parse(value)) ? value : null);

const inlines = (value: unknown): Inline[] => list(value).flatMap((item) => inline(item) ?? []);

function inline(value: unknown): Inline | undefined {
  if (value === "LineBreak") return value;
  const { Text, Strong, Emphasis, Code, Link, Sub, Sup } = fields(value);
  if (typeof Text === "string") return { Text };
  if (typeof Code === "string") return { Code };
  if (Strong) return { Strong: inlines(Strong) };
  if (Emphasis) return { Emphasis: inlines(Emphasis) };
  if (Sub) return { Sub: inlines(Sub) };
  if (Sup) return { Sup: inlines(Sup) };
  if (Link) return { Link: { url: string(fields(Link).url), text: inlines(fields(Link).text) } };
}

const blocks = (value: unknown): Block[] =>
  list(value).flatMap((item, id) => {
    const kind = blockKind(fields(item).kind);
    return kind ? { id, kind } : [];
  });

function blockKind(value: unknown): BlockKind | undefined {
  if (value === "Divider") return value;
  const { Paragraph, Heading, List, Quote, Code, Image, Table, Collapsible, Video, Audio } = fields(value);
  if (Paragraph) return { Paragraph: { text: inlines(fields(Paragraph).text) } };
  if (Heading) {
    const { level, text } = fields(Heading);
    return { Heading: { level: typeof level === "number" ? level : 6, text: inlines(text) } };
  }
  if (List) {
    const { ordered, items } = fields(List);
    return { List: { ordered: ordered === true, items: list(items).filter(Array.isArray).map(blocks) } };
  }
  if (Quote) return { Quote: { blocks: blocks(fields(Quote).blocks) } };
  if (Code) {
    const { language, text } = fields(Code);
    return typeof text === "string" ? { Code: { language: optional(language), text } } : undefined;
  }
  if (Image) {
    const { src, alt, caption } = fields(Image);
    return typeof src === "string" ? { Image: { src, alt: string(alt), caption: inlines(caption) } } : undefined;
  }
  if (Table) return { Table: { rows: list(fields(Table).rows).filter(Array.isArray).map(cells) } };
  if (Collapsible) {
    const { summary, blocks: inner } = fields(Collapsible);
    return { Collapsible: { summary: inlines(summary), blocks: blocks(inner) } };
  }
  if (Video) {
    const src = fields(Video).src;
    return typeof src === "object" && src ? { Video: { src: src as VideoRef } } : undefined;
  }
  if (Audio) return { Audio: {} };
}

function source(value: unknown): ArticleSource {
  const { title, discussion, points } = fields(value);
  return {
    title: string(title), discussion: optional(discussion),
    points: typeof points === "number" && Number.isFinite(points) ? points : null,
  };
}

/** The name of a small copy becomes a part of an address. */
const file = (value: unknown) => (/^[0-9a-f]{64}$/.test(string(value)) ? string(value) : null);

/** Words without a name or a text are nobody's. */
function comment(value: unknown): Comment | null {
  const { feed, host, language, blocks: received, icon } = fields(value);
  const said = blocks(received);
  if (!string(feed) || said.length === 0) return null;
  return { feed: string(feed), host: optional(host), language: optional(language), blocks: said, icon: file(icon) };
}

const seconds = (value: unknown) => (typeof value === "number" && Number.isFinite(value) && value > 0 ? value : null);

/** A hash becomes a part of an address. Empty when it is not one. */
const hash = (value: unknown) => (/^[0-9a-f]{8}$/.test(string(value)) ? string(value) : "");

function episode(value: unknown): Episode | null {
  const { hash: received, seconds: length, position } = fields(value);
  if (!hash(received)) return null;
  return { hash: hash(received), seconds: seconds(length), position: seconds(position) ?? 0 };
}

/** A cell that is not one stays as an empty cell, or the rest of its row would move. */
const cells = (row: unknown[]): Cell[] =>
  row.map((cell) => ({ header: Boolean(fields(cell).header), text: inlines(fields(cell).text) }));

/** The article without what has the wrong type or an unknown kind. */
export function validArticle(article: ArticleView): ArticleView {
  return {
    ...article,
    title: string(article.title),
    opening: string(article.opening),
    authors: strings(article.authors),
    site: string(article.site),
    url: optional(article.url),
    published: date(article.published),
    updated: date(article.updated),
    language: optional(article.language),
    tags: strings(article.tags),
    topics: strings(article.topics),
    wordCount: Number.isFinite(article.wordCount) ? article.wordCount : 0,
    pageError: optional(article.pageError) as PageError | null,
    blocks: blocks(article.blocks),
    comment: comment(article.comment),
    icon: file(article.icon),
    // All positions stay: a discussion, link, image or file is opened by its number.
    sources: list(article.sources).map(source),
    links: list(article.links).map(string),
    images: list(article.images).map(string),
    episode: episode(article.episode),
    media: list(article.media).map(hash),
  };
}
