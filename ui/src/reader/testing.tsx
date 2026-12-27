import { render } from "@testing-library/react";
import type { ComponentProps } from "react";
import type { Api, ArticleView, Block, BlockKind, Inline } from "@/api";
import { ApiContext } from "@/api/context";
import { createSampleApi } from "@/api/sample";
import "@/i18n";
import { Reader } from "./Reader";

let next = 0;
export const block = (kind: BlockKind): Block => ({ id: next++, kind });
export const p = (...text: Inline[]) => block({ Paragraph: { text } });
export const text = (value: string): Inline => ({ Text: value });
export const link = (url: string, label: string): Inline => ({ Link: { url, text: [text(label)] } });

export const article = (changes: Partial<ArticleView> = {}): ArticleView => ({
  id: "a1", title: "The title", authors: [], site: "The site", url: "https://site.example/a1",
  published: null, updated: null, language: "en", tags: [], wordCount: 0, saved: false, done: false,
  isExcerpt: false, blocks: [], links: [], images: [], ...changes,
});

/** Shows one article, with an API of its own. */
export function showReader(
  shown: Partial<ArticleView> = {},
  api: Partial<Api> = {},
  props: Partial<ComponentProps<typeof Reader>> = {},
  container?: HTMLElement,
) {
  const full: Api = { ...createSampleApi(), openArticle: async () => article(shown), ...api };
  const page = (changes: Partial<ComponentProps<typeof Reader>> = {}) => (
    <ApiContext value={full}>
      <Reader articleId="a1" {...props} {...changes} />
    </ApiContext>
  );
  const view = render(page(), { container });
  return { ...view, api: full, update: (changes: typeof props) => view.rerender(page(changes)) };
}
