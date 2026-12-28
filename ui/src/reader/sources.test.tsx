import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { ArticleSource, Missing, PageError } from "@/api";
import i18n from "@/i18n";
import { article, p, showReader, text } from "./testing";

afterEach(async () => {
  vi.restoreAllMocks();
  await i18n.changeLanguage("en");
});

const talk = "https://talk.example/item?id=1";
const source = (title: string, changes: Partial<ArticleSource> = {}): ArticleSource => ({
  title, discussion: null, points: null, ...changes,
});
const sources = async () => within(await screen.findByRole("list", { name: i18n.t("reader.sources") })).getAllByRole("listitem");

test("an article of several sources lists them, and the points open the discussion", async () => {
  const openDiscussion = vi.fn(async () => {});
  showReader({ sources: [source("A blog"), source("Hacker News", { discussion: talk, points: 123 })] }, { openDiscussion });
  expect((await sources()).map((item) => item.textContent)).toEqual(["A blog", "Hacker News, 123 points"]);
  expect(screen.getAllByRole("link")).toHaveLength(1);
  await userEvent.click(screen.getByRole("link", { name: "Hacker News, 123 points" }));
  expect(openDiscussion).toHaveBeenCalledExactlyOnceWith("a1", 1, talk);
});

test("one source with a discussion shows it, and one without adds nothing", async () => {
  const { unmount } = showReader({ sources: [source("Hacker News", { discussion: talk, points: 5 })] });
  expect(await sources()).toHaveLength(1);
  unmount();
  showReader({ sources: [source("A blog", { points: 3 })] });
  expect(await screen.findByRole("article")).toHaveTextContent(/^The titleThe site$/);
});

test.each([
  ["en", 1, "Hacker News, 1 point"],
  ["en", 12345, "Hacker News, 12,345 points"],
  ["es", 1, "Hacker News, 1 punto"],
  ["es", 12345, "Hacker News, 12.345 puntos"],
  ["pt", 1, "Hacker News, 1 ponto"],
  ["pt", 12345, "Hacker News, 12.345 pontos"],
  ["en", null, "Hacker News, discussion"],
  ["es", null, "Hacker News, conversación"],
  ["pt", null, "Hacker News, discussão"],
])("in %s, %s points are written as in that language", async (language, points, name) => {
  await i18n.changeLanguage(language);
  showReader({ sources: [source("Hacker News", { discussion: talk, points })] });
  expect(await screen.findByRole("link", { name })).toBeVisible();
});

test("a discussion shows where it leads before it opens", async () => {
  showReader({ sources: [source("Hacker News", { discussion: "https://evil.example/https://news.ycombinator.com", points: 1 })] });
  const link = await screen.findByRole("link");
  expect(link).toHaveAccessibleDescription("evil.example");
  expect(link).not.toHaveAttribute("href");
  await userEvent.hover(link);
  expect(screen.getByText("evil.example")).toBeVisible();
});

test("a discussion that cannot be opened says so", async () => {
  showReader(
    { sources: [source("Hacker News", { discussion: talk, points: 1 })] },
    { openDiscussion: () => Promise.reject("not_found") },
  );
  await userEvent.click(await screen.findByRole("link"));
  expect(await screen.findByRole("alert")).toHaveTextContent("The link could not be opened.");
});

test("hostile sources are ordinary text, and keep their positions", async () => {
  const openDiscussion = vi.fn(async () => {});
  const title = "</source><img src=x onerror=alert(1)>{{points}}";
  showReader({
    sources: [
      null, { title: 5, discussion: {}, points: "many" },
      source("Script", { discussion: "javascript:alert(1)", points: 2 }),
      source(title, { discussion: talk, points: 7 }),
    ] as ArticleSource[],
  }, { openDiscussion });
  expect((await sources()).map((item) => item.textContent)).toEqual(["Script, 2 points", `${title}, 7 points`]);
  expect(document.querySelector("img")).toBeNull();
  expect(screen.getByText(title).tagName).toBe("BDI");
  await userEvent.click(screen.getByRole("link"));
  expect(openDiscussion).toHaveBeenCalledExactlyOnceWith("a1", 3, talk);
});

test("sources that arrive while reading are shown", async () => {
  let known = [source("A blog")];
  const { api } = showReader({}, { openArticle: async () => article({ sources: known }) });
  await screen.findByRole("article");
  known = [...known, source("Hacker News", { discussion: talk, points: 9 })];
  await act(() => api.refresh());
  expect(await sources()).toHaveLength(2);
});

const missing: [Missing, PageError, Record<"en" | "es" | "pt", string>][] = [
  ["update", "network", {
    en: "This may be an older version: the newest one could not be loaded.",
    es: "Quizás esta sea una versión anterior: no se pudo cargar la más nueva.",
    pt: "Esta pode ser uma versão anterior: não foi possível carregar a mais nova.",
  }],
  ["pictures", "unusable", {
    en: "The pictures of this article could not be loaded: its page has none that fit this text.",
    es: "No se pudieron cargar las imágenes de este artículo: su página no tiene ninguna que corresponda a este texto.",
    pt: "Não foi possível carregar as imagens deste artigo: a página dele não tem nenhuma que corresponda a este texto.",
  }],
  ["page", "unusable", {
    en: "This is the text from the feed, because the full page could not be used.",
    es: "Este es el texto de la fuente, porque no se pudo usar la página completa.",
    pt: "Este é o texto da fonte, porque não foi possível usar a página completa.",
  }],
];

test.each(missing.flatMap(([what, why, texts]) =>
  (["en", "es", "pt"] as const).map((language) => [what, language, why, texts[language]] as const),
))("a missing %s is told in %s", async (what, language, pageError, reason) => {
  await i18n.changeLanguage(language);
  showReader({ missing: what, pageError, blocks: [p(text("the text"))] });
  expect(await screen.findByText(reason)).toBeVisible();
  expect(screen.getByText("the text")).toBeVisible();
});

test.each<PageError>(["network", "not_found", "not_a_page", "home_page", "unusable", "server"])(
  "after %s, an older version and the text of a feed are never called incomplete",
  async (pageError) => {
    const { unmount } = showReader({ missing: "update", pageError });
    expect(await screen.findByText(/may be an older version/)).toBeVisible();
    expect(screen.queryByText(/full article|excerpt|PDF/)).toBeNull();
    unmount();
    showReader({ missing: "page", pageError });
    expect(await screen.findByText(/text from the feed/)).toBeVisible();
    expect(screen.queryByText(/full article|excerpt|PDF/)).toBeNull();
  },
);

test("one source with a discussion that cannot be opened adds nothing", async () => {
  showReader({ sources: [source("A blog", { discussion: "javascript:alert(1)" })] });
  expect(await screen.findByRole("article")).toHaveTextContent(/^The titleThe site$/);
});

test("a discussion without a name has that of its site", async () => {
  showReader({ sources: [source("", { discussion: talk, points: 2 })] });
  expect(await screen.findByRole("link", { name: "talk.example, 2 points" })).toBeVisible();
});

test.each([
  ["en", 1234, "1,234 points"], ["en", null, "Discussion"], ["es", 1, "1 punto"], ["es", null, "Conversación"], ["pt", null, "Discussão"],
])("in %s, one source is not named twice: %s points", async (language, points, name) => {
  await i18n.changeLanguage(language);
  showReader({ sources: [source("The site", { discussion: talk, points })] });
  expect(await screen.findByRole("link", { name })).toBeVisible();
  expect(screen.getAllByText("The site")).toHaveLength(1);
});
