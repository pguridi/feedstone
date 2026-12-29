import type { ArticleView, Block, Card } from "@/api";
import { visitBlocks } from "@/reader/blocks/visit";

/** A file that Rust knows by its article, its place in there, and the hash of its address. */
export type Media = { articleId: string; item: "episode" | number; hash: string };

/** What the bar shows and plays. */
export type Track = Media & {
  /** Of an article or a feed, so it can be anything, also empty. */
  title: string;
  site: string;
  /** Which sound of the text it is, from 1, or the only one. Null for an episode, and for a video. */
  place: number | "only" | null;
  /** How long the feed says that it is. */
  seconds: number | null;
  hasOriginal: boolean;
  /** Its article, to open it from any screen. */
  card: Card;
};

const cardOf = ({ id, title, opening, site, authors, published, tags, saved, done, icon }: ArticleView): Card => ({
  id, title: title || opening, site, author: authors[0] ?? null, date: published ?? "", tags, read: true, saved, done, reason: null, feeds: [], icon, thumbnail: null,
});

const trackOf = (article: ArticleView, media: Pick<Media, "item" | "hash">, seconds: number | null = null): Track => {
  const card = cardOf(article);
  return { articleId: article.id, ...media, title: card.title, site: article.site, place: null, seconds, hasOriginal: article.url !== null, card };
};

export const episodeOf = (article: ArticleView): Track | null =>
  article.episode && trackOf(article, { item: "episode", hash: article.episode.hash }, article.episode.seconds);

const isSound = ({ kind }: Block) => typeof kind !== "string" && "Audio" in kind;

/** The blocks with a file, also inside other blocks, in the order in which Rust counts them. */
function mediaIn(blocks: Block[]): Block[] {
  const found: Block[] = [];
  visitBlocks(blocks, (block) => {
    const { kind } = block;
    if (isSound(block) || (typeof kind !== "string" && "Video" in kind && "File" in kind.Video.src)) found.push(block);
  });
  return found;
}

/**
 * What the blocks of an article play. Empty when it is not sure which file belongs to which block. One
 * whose hash is broken is left out, and the others keep their numbers.
 */
export function tracksOf(article: ArticleView): Map<Block, Track> {
  const { blocks, comment, media } = article;
  const own = mediaIn(blocks);
  const all = [...own, ...mediaIn(comment?.blocks ?? [])];
  if (all.length !== media.length) return new Map();
  const isOnly = all.filter(isSound).length === 1;
  let sounds = 0;
  const tracks = new Map<Block, Track>();
  all.forEach((block, item) => {
    const place = !isSound(block) ? null : isOnly ? "only" : ++sounds;
    const hash = media[item]!;
    if (!hash) return;
    // The words of a feed never stand under the name of the other site, and neither does its sound.
    const words = item >= own.length && comment && { title: comment.feed, site: comment.host ?? "", hasOriginal: false };
    tracks.set(block, { ...trackOf(article, { item, hash }), place, ...words });
  });
  return tracks;
}

/** The same file as it is in the article now: a feed can give it a new address with each refresh. */
export function renewed(media: Media, { episode, media: hashes }: ArticleView): Media {
  if (media.item === "episode") return episode ? { ...media, hash: episode.hash } : media;
  const item = hashes.indexOf(media.hash);
  return item < 0 ? media : { ...media, item };
}
