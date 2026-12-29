import { render } from "@testing-library/react";
import type { ComponentProps, ReactNode } from "react";
import type { Api, ArticleHistory, ArticleView, Block, BlockKind, Comparison, How, Inline, Line, LineKind, VersionInfo } from "@/api";
import { ApiContext } from "@/api/context";
import { createSampleApi } from "@/api/sample";
import "@/i18n";
import { SettingsContext } from "@/settings/context";
import { useStoredSettings } from "@/settings/useStoredSettings";
import { Reader } from "./Reader";

let next = 0;
export const block = (kind: BlockKind): Block => ({ id: next++, kind });
export const p = (...text: Inline[]) => block({ Paragraph: { text } });
export const text = (value: string): Inline => ({ Text: value });
export const link = (url: string, label: string): Inline => ({ Link: { url, text: [text(label)] } });

export const image = (src: string, alt = "") => block({ Image: { src, alt, caption: [] } });

export const article = (changes: Partial<ArticleView> = {}): ArticleView => ({
  id: "a1", title: "The title", opening: "", authors: [], site: "The site", url: "https://site.example/a1",
  published: null, updated: null, language: "en", tags: [], topics: [], wordCount: 0, saved: false, done: false,
  isExcerpt: false, pageError: null, missing: null, sources: [], blocks: [], comment: null, icon: null, links: [], images: [], episode: null, media: [],
  version: null, history: { count: 0, updatedAt: null, compareWith: null, waiting: null }, ...changes,
});

/** A time on a day of this December, as Rust writes it. */
const december = (day: number, hour: number, minute: number) =>
  new Date(new Date().getFullYear(), 11, day, hour, minute).toISOString();
const [first, second, third] = [december(27, 9, 12), december(27, 18, 40), december(28, 14, 10)];

const info = (id: string | null, seenAt: string, changes: Partial<VersionInfo> = {}): VersionInfo => ({
  id, seenAt, source: "feed", isNewest: false, isFirst: false, isRead: false, isSaved: false, ...changes,
});

/** An article that was updated twice, after the user read its first text. */
export const updated: ArticleHistory = { count: 3, updatedAt: third, compareWith: "v1", waiting: null };
export const updatedVersions = [
  info(null, third, { isNewest: true, isRead: true }), info("v2", second), info("v1", first, { isFirst: true, isRead: true }),
];

/** One whose shown text is not the newest. */
export const waiting = (why: "saved" | "short"): ArticleHistory => ({
  count: 2, updatedAt: null, compareWith: "v3", waiting: { id: "v3", seenAt: third, why },
});
export const waitingVersions = [
  info("v3", third, { isNewest: true }), info(null, first, { isFirst: true, isRead: true, isSaved: true }),
];

/** Of a comparison: "= the same", "- removed" or "+ added", each with the space before its words. */
export function line(kind: LineKind, pieces: string[], other: Line["other"] = null): Line {
  const how: Record<string, How> = { "=": "same", "-": "removed", "+": "added" };
  return { kind, other, pieces: pieces.map((piece) => ({ how: how[piece[0]!]!, text: piece.slice(1) })) };
}
export const lines = (...all: Line[]): Comparison => ({
  type: "lines", lines: all, hasChangedWords: all.some(({ pieces }) => pieces.some(({ how }) => how !== "same")),
});

/** Settings as in the app, loaded from the API of the test. */
const WithSettings = ({ children }: { children: ReactNode }) => (
  <SettingsContext value={useStoredSettings()}>{children}</SettingsContext>
);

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
      <WithSettings>
        <Reader articleId="a1" {...props} {...changes} />
      </WithSettings>
    </ApiContext>
  );
  const view = render(page(), { container });
  return { ...view, api: full, update: (changes: typeof props) => view.rerender(page(changes)) };
}
