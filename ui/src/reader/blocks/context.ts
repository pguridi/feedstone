import { createContext, useContext } from "react";
import type { ArticleView, Block, Inline } from "@/api";
import type { VersionActions } from "../useVersions";
import { tracksOf } from "@/player/tracks";
import { articleDirection, textDirection } from "../direction";
import { headingLevels } from "./headings";

const positions = (addresses: string[]) => new Map(addresses.map((address, i) => [address, i]));

/** What the blocks need to know about their article. Looking up an address must not scan the list. */
export const describeArticle = (article: ArticleView) => {
  const { id, version, url, title, language, blocks, links, images } = article;
  return {
    id,
    version,
    direction: articleDirection(language, title),
    hasOriginal: url !== null,
    links: positions(links),
    images: positions(images),
    headings: headingLevels(blocks),
    /** What the blocks with a file play. */
    tracks: tracksOf(article),
  };
};

export type Pointer = "mouse" | "focus";

/** Makes a link show its address in an element, or nowhere. */
export type ShowIn = (corner: HTMLElement | null) => void;

export type ArticleActions = {
  /** `url` is the address that the link shows, and `version` that of the article. */
  openLink(link: number, url: string, version: string | null): void;
  openOriginal(): void;
  /** Like `openLink`, by the position of its source. */
  openDiscussion(source: number, url: string): void;
  /**
   * Tells that the mouse or the focus is on a link, or has left it. The latest link shows its address.
   * `still` when the mouse did not move, but the page moved under it.
   */
  point(by: Pointer, show: ShowIn | null, still?: boolean): void;
  /**
   * Makes a change that resizes an element, without moving what is being read below it. `box` is what
   * stands around the element when that may hide a part of it: only the box moves what is below.
   */
  keepPlace(element: Element, resize: () => void, box?: Element): void;
  /** Never changes. */
  versions: VersionActions;
};

type ArticleContextValue = ReturnType<typeof describeArticle> & ArticleActions;

export const ArticleContext = createContext<ArticleContextValue | null>(null);

export const useArticle = () => useContext(ArticleContext)!;

/** The direction of a text inside the article. */
export const useDirection = (content: Inline[] | Block[][] | { Text: string }) =>
  textDirection(content, useArticle().direction);

