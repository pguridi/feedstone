import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { ArticleView, ErrorCode } from "@/api";
import i18n from "@/i18n";
import { article, p, showReader, text } from "./testing";

afterEach(() => i18n.changeLanguage("en"));

test("the header has title, authors, site, dates, reading time and tags", async () => {
  showReader({
    authors: ["Ines Holt", "Tomas Reed"], tags: ["Rust", "async"], wordCount: 1000,
    published: "2026-12-20T12:00:00Z", updated: "2026-12-22T12:00:00Z",
  });
  expect(await screen.findByRole("heading", { level: 1, name: "The title" })).toBeVisible();
  for (const name of ["Ines Holt", "Tomas Reed", "The site", "Rust", "async"]) {
    expect(screen.getByText(name)).toBeVisible();
  }
  expect(screen.getByText("December 20, 2026")).toHaveAttribute("datetime", "2026-12-20T12:00:00Z");
  expect(screen.getByText(/Updated/)).toHaveTextContent("Updated December 22, 2026");
  expect(screen.getByText("5 min read")).toBeVisible();
});

test("what is not known is left out", async () => {
  showReader();
  const shown = await screen.findByRole("article");
  expect(shown).toHaveTextContent(/^The titleThe site$/);
});

test("an update on the day of publication is not repeated", async () => {
  showReader({ published: "2026-12-20T12:00:00Z", updated: "2026-12-20T12:30:00Z" });
  await screen.findByRole("article");
  expect(screen.queryByText(/Updated/)).toBeNull();
});

test("the texts and dates follow the chosen language", async () => {
  await i18n.changeLanguage("es");
  showReader({ published: "2026-12-20T12:00:00Z", wordCount: 1000 });
  expect(await screen.findByText("20 de diciembre de 2026")).toBeVisible();
  expect(screen.getByText("5 min de lectura")).toBeVisible();
});

test("the article has its own language and direction", async () => {
  showReader({ language: "ar", title: "تجربتي", blocks: [p(text("المترجم"))] });
  const shown = await screen.findByRole("article");
  expect(shown).toHaveAttribute("lang", "ar");
  expect(shown).toHaveAttribute("dir", "auto");
  // The app's own words are not in the article's language, and do not decide its direction.
  expect(screen.getByText("المترجم").closest("[dir]")).not.toBe(shown);
});

test("dates and reading time keep their order in a right-to-left article", async () => {
  showReader({
    language: "ar", title: "تجربتي", wordCount: 1000,
    published: "2026-12-20T12:00:00Z", updated: "2026-12-22T12:00:00Z",
  });
  await screen.findByRole("article");
  for (const own of ["December 20, 2026", /^Updated/, "5 min read"]) {
    expect(screen.getByText(own).closest("bdi")).toHaveAttribute("lang", "en");
  }
});

test("without a language none is claimed", async () => {
  showReader({ language: null });
  expect(await screen.findByRole("article")).not.toHaveAttribute("lang");
});

test("an excerpt says so and offers the original page", async () => {
  const openOriginal = vi.fn(async () => {});
  showReader({ isExcerpt: true, wordCount: 1000 }, { openOriginal });
  expect(await screen.findByText(/only an excerpt/)).toBeVisible();
  expect(screen.queryByText(/min read/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Open the original page" }));
  expect(openOriginal).toHaveBeenCalledWith("a1");
});

test("without an address the original page is not offered", async () => {
  showReader({ isExcerpt: true, url: null });
  expect(await screen.findByText(/only an excerpt/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Open the original page" })).toBeNull();
});

test("an original page that cannot be opened says so", async () => {
  showReader({ isExcerpt: true }, { openOriginal: () => Promise.reject("refused") });
  await userEvent.click(await screen.findByRole("button", { name: "Open the original page" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The link could not be opened");
});

test("the toolbar has the given actions, and Back only when there is a way back", async () => {
  const onBack = vi.fn();
  const { update } = showReader({}, {}, { actions: <button>Mine</button> });
  await screen.findByRole("article");
  expect(screen.getByRole("button", { name: "Mine" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  update({ onBack });
  await userEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(onBack).toHaveBeenCalledOnce();
});

test.each<[ErrorCode, RegExp]>([
  ["network", /Check your connection/],
  ["timeout", /Check your connection/],
  ["not_found", /no longer here/],
  ["storage", /could not be opened/],
])("the failure %s is explained, and trying again works", async (code, message) => {
  let failed = false;
  const openArticle = async () => {
    if (failed) return article();
    failed = true;
    throw code;
  };
  showReader({}, { openArticle }, { onBack: () => {} });
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  expect(screen.getByRole("button", { name: "Back" })).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("article")).toBeVisible();
});

test("a slow answer for the article before is ignored", async () => {
  const answers = new Map<string, (view: ArticleView) => void>();
  const openArticle = (id: string) => new Promise<ArticleView>((resolve) => answers.set(id, resolve));
  const { update } = showReader({}, { openArticle });
  expect(await screen.findByRole("status")).toHaveTextContent("Loading");
  update({ articleId: "a2" });
  await waitFor(() => expect(answers.has("a2")).toBe(true));
  answers.get("a2")!(article({ id: "a2", title: "Second" }));
  expect(await screen.findByRole("heading", { name: "Second" })).toBeVisible();
  answers.get("a1")!(article({ title: "First" }));
  await Promise.resolve();
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Second");
});

test("the article takes the focus for scrolling, unless something else has it", async () => {
  const { unmount } = showReader();
  await screen.findByRole("article");
  expect(screen.getByRole("region", { name: "The title" })).toHaveFocus();
  unmount();
  const field = document.body.appendChild(document.createElement("input"));
  field.focus();
  showReader();
  await screen.findByRole("article");
  expect(field).toHaveFocus();
  field.remove();
});
