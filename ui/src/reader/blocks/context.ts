import { createContext, useContext } from "react";
import type { ArticleView } from "@/api";
import { headingLevels } from "./headings";

const positions = (addresses: string[]) => new Map(addresses.map((address, i) => [address, i]));

/** What the blocks need to know about their article. Looking up an address must not scan the list. */
export const describeArticle = ({ id, url, blocks, links, images }: ArticleView) => ({
  id,
  hasOriginal: url !== null,
  links: positions(links),
  images: positions(images),
  headings: headingLevels(blocks),
});

type ArticleContextValue = ReturnType<typeof describeArticle> & {
  openLink(link: number): void;
  openOriginal(): void;
  /** Shows where a link goes, or stops showing it. */
  point(address: string | null): void;
};

export type ArticleActions = Pick<ArticleContextValue, "openLink" | "openOriginal" | "point">;

export const ArticleContext = createContext<ArticleContextValue | null>(null);

export const useArticle = () => useContext(ArticleContext)!;

