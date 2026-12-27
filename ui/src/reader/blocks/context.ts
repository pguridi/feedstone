import { createContext, useContext } from "react";
import type { ArticleView, Block, Inline } from "@/api";
import { articleDirection, textDirection } from "../direction";
import { headingLevels } from "./headings";

const positions = (addresses: string[]) => new Map(addresses.map((address, i) => [address, i]));

/** What the blocks need to know about their article. Looking up an address must not scan the list. */
export const describeArticle = ({ id, url, title, language, blocks, links, images }: ArticleView) => ({
  id,
  direction: articleDirection(language, title),
  hasOriginal: url !== null,
  links: positions(links),
  images: positions(images),
  headings: headingLevels(blocks),
});

export type Pointer = "mouse" | "focus";

export type ArticleActions = {
  openLink(link: number): void;
  openOriginal(): void;
  /** Shows where the link under the mouse or with the focus goes, or stops showing it. */
  point(by: Pointer, address: string | null): void;
  /** Makes a change that resizes an element, without moving what is being read below it. */
  keepPlace(element: Element, resize: () => void): void;
};

type ArticleContextValue = ReturnType<typeof describeArticle> & ArticleActions;

export const ArticleContext = createContext<ArticleContextValue | null>(null);

export const useArticle = () => useContext(ArticleContext)!;

/** The direction of a text inside the article. */
export const useDirection = (content: Inline[] | Block[][] | { Text: string }) =>
  textDirection(content, useArticle().direction);

