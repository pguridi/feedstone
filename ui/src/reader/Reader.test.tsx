import { act, fireEvent, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { ArticleView, ErrorCode } from "@/api";
import i18n from "@/i18n";
import { article, block, link, p, showReader, text } from "./testing";

afterEach(() => i18n.changeLanguage("en"));

const surface = () => screen.getByRole("article").closest("section")!;

/** An API whose answers arrive when the test says so. */
function slowArticles() {
  const waiting = new Map<string, { resolve: (view: ArticleView) => void; reject: (code: ErrorCode) => void }>();
  const openArticle = (id: string) =>
    new Promise<ArticleView>((resolve, reject) => waiting.set(id, { resolve, reject }));
  /** Waits for React to show the answer, or to ignore it. */
  const settle = (respond: () => void) => act(async () => {
    respond();
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
  return {
    openArticle,
    answer: (id: string, view: Partial<ArticleView> = {}) => settle(() => waiting.get(id)!.resolve(article({ id, ...view }))),
    fail: (id: string) => settle(() => waiting.get(id)!.reject("network")),
  };
}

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
  expect(shown).toHaveAttribute("dir", "rtl");
});

test("each text has its own direction, and the whole body never looks for one", async () => {
  const said = (value: string) => [text(value)];
  showReader({
    language: "ar",
    title: "iPhone",
    images: ["https://i.example/1"],
    blocks: [
      p(text("paragraph")), block({ Heading: { level: 2, text: said("heading") } }),
      block({ List: { ordered: false, items: [[p(text("item"))]] } }),
      block({ Quote: { blocks: [p(text("quote"))] } }),
      block({ Collapsible: { summary: said("summary"), blocks: [] } }),
      block({ Table: { rows: [[{ header: true, text: said("head") }, { header: false, text: said("cell") }]] } }),
      block({ Image: { src: "https://i.example/1", alt: "", caption: said("caption") } }),
      block({ Image: { src: "https://i.example/2", alt: "description", caption: [] } }),
    ],
  });
  const shown = await screen.findByRole("article");
  for (const own of ["iPhone", "paragraph", "heading", "item", "quote", "summary", "head", "cell", "caption", "description"]) {
    expect(screen.getByText(own), own).toHaveAttribute("dir", "ltr");
  }
  expect(shown.querySelector("ul")).toHaveAttribute("dir", "ltr");
  expect(shown).toHaveAttribute("dir", "rtl");
  // WebKit searches an element with "auto" again for each node added to it, which freezes long articles.
  expect(shown.querySelector('[dir="auto"]')).toBeNull();
});

test("in a list only the words have their own direction, so that they stay beside their number", async () => {
  showReader({
    language: "ar",
    blocks: [block({ List: { ordered: true, items: [[p(text("الشاشة أوضح والبطارية أفضل"))], [p(text("Faster"))]] } })],
  });
  const words = await screen.findByText("Faster");
  expect(words).toHaveAttribute("dir", "ltr");
  // WebKit puts the number on the side where this one starts.
  expect(words.closest("p")).not.toHaveAttribute("dir");
  expect(words.closest("ol")).toHaveAttribute("dir", "rtl");
});

test("the site name cannot reorder the words around it", async () => {
  showReader({ site: "دفتر" });
  expect((await screen.findByText("دفتر")).tagName).toBe("BDI");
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
  const openArticle = vi.fn(async () => article()).mockRejectedValueOnce(code);
  showReader({}, { openArticle }, { onBack: () => {} });
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  expect(screen.getByRole("button", { name: "Back" })).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("article")).toBeVisible();
});

test("a late answer for the article before is ignored", async () => {
  const { openArticle, answer } = slowArticles();
  const { update } = showReader({}, { openArticle });
  expect(await screen.findByRole("status")).toHaveTextContent("Loading");
  update({ articleId: "a2" });
  await answer("a2", { title: "Second" });
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Second");
  await answer("a1", { title: "First" });
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Second");
});

test("the article before is not shown while the next one loads", async () => {
  const { openArticle, answer } = slowArticles();
  const { update } = showReader({}, { openArticle });
  await answer("a1");
  update({ articleId: "a2" });
  expect(screen.queryByRole("article")).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("Loading");
});

test("another article starts at the top", async () => {
  const { openArticle, answer } = slowArticles();
  const { update } = showReader({}, { openArticle });
  await answer("a1");
  const scroller = surface();
  scroller.scrollTop = 900;
  update({ articleId: "a2" });
  await answer("a2");
  expect(scroller.scrollTop).toBe(0);
});

test("loading the shown article again keeps the place, the address and, if it fails, the article", async () => {
  const url = "https://one.example/";
  const view = { links: [url], blocks: [p(link(url, "go"))] };
  const { openArticle, answer, fail } = slowArticles();
  const { update } = showReader({}, { openArticle });
  await answer("a1", view);
  for (const reload of [() => answer("a1", view), () => fail("a1")]) {
    update({ articleId: "a2" });
    update({ articleId: "a1" });
    surface().scrollTop = 900;
    fireEvent.mouseEnter(screen.getByRole("link"));
    await reload();
    expect(screen.getByRole("article")).toBeVisible();
    expect(surface().scrollTop).toBe(900);
    expect(screen.getByText("one.example")).toBeVisible();
  }
});

test("after loading again, the address and the image are those of the new version", async () => {
  const [good, evil, src] = ["https://good.example/", "https://evil.example/", "https://i.example/1"];
  const picture = (address: string) => block({ Image: { src: address, alt: "A cat", caption: [] } });
  const { openArticle, answer } = slowArticles();
  const { update } = showReader({}, { openArticle });
  const again = () => {
    update({ articleId: "a2" });
    update({ articleId: "a1" });
  };
  await answer("a1", { links: [good], images: [src], blocks: [p(link(good, "go")), picture(src)] });
  again();
  fireEvent.mouseEnter(screen.getByRole("link"));
  fireEvent.error(screen.getByRole("img"));
  expect(screen.queryByRole("img")).toBeNull();
  // The same place now has another link and another image.
  await answer("a1", { links: [evil, good], images: [`${src}/new`], blocks: [p(link(evil, "go"), link(good, "two")), picture(`${src}/new`)] });
  expect(screen.getByText("evil.example")).toBeVisible();
  expect(screen.queryByText("good.example")).toBeNull();
  expect(screen.getByRole("img")).toBeVisible();
  again();
  fireEvent.mouseEnter(screen.getByRole("link", { name: "go" }));
  // Now there is no link, and the text is still under the mouse.
  await answer("a1", { links: [good], blocks: [p(text("go"), link(good, "two"))] });
  expect(screen.queryByText("evil.example")).toBeNull();
  act(() => screen.getByRole("link", { name: "two" }).focus());
  expect(screen.getByText("good.example")).toBeVisible();
});

/** Data that the types rule out, as from another version. */
const broken = (value: unknown) => value as never;

test("what is not known or has the wrong type is left out, and the rest is shown", async () => {
  const url = "https://one.example/";
  const openLink = vi.fn(async () => {});
  showReader({
    authors: broken([{ name: "x" }, "Ines Holt"]), tags: broken(null), site: broken(7),
    published: "not a date", updated: broken({}), wordCount: broken("many"), language: broken(5),
    links: broken([null, url]), images: broken(undefined),
    blocks: broken([
      null, 5, "Hologram", { id: 1 }, { id: 2, kind: null }, { id: 3, kind: { Hologram: {} } },
      { id: 4, kind: { Paragraph: null } }, { id: 5, kind: { Paragraph: { text: null } } },
      { id: 6, kind: { List: { items: [null, [p(text("in a list"))]] } } },
      { id: 7, kind: { Table: { rows: [null, [null, { header: 1, text: [text("in a table")] }]] } } },
      { id: 8, kind: { Heading: { level: "x", text: [text("a heading")] } } },
      { id: 9, kind: { Image: { src: {}, alt: {}, caption: {} } } },
      { id: 10, kind: { Video: { src: null } } }, { id: 11, kind: { Code: { text: {} } } },
      p(broken({ Text: { deep: 1 } }), broken({ Blink: [text("no")] }), broken(null), text("the end"), link(url, "go")),
    ]),
  }, { openLink });
  expect(await screen.findByText("Ines Holt")).toBeVisible();
  for (const kept of ["in a list", "in a table", "a heading"]) expect(screen.getByText(kept)).toBeVisible();
  expect(screen.getByRole("article")).toHaveTextContent("the end");
  expect(screen.getByRole("article")).not.toHaveTextContent(/Invalid|object|NaN|Updated|Image not available/);
  // A position that is left out must not move the ones after it: the number is what gets opened.
  await userEvent.click(screen.getByRole("link", { name: "go" }));
  expect(openLink).toHaveBeenCalledWith("a1", 1);
});

test("an article that cannot be drawn says so, with the ways out still working", async () => {
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  const openOriginal = vi.fn(async () => {});
  const onBack = vi.fn();
  let damaged = true;
  const openArticle = async () => {
    const view = article();
    if (damaged) Object.defineProperty(view, "title", { get: () => { throw new Error("damaged"); } });
    return view;
  };
  const { update } = showReader({}, { openArticle, openOriginal }, { onBack });
  expect(await screen.findByRole("alert")).toHaveTextContent("could not be opened");
  await userEvent.click(screen.getByRole("button", { name: "Open the original page" }));
  expect(openOriginal).toHaveBeenCalledWith("a1");
  await userEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(onBack).toHaveBeenCalledOnce();
  damaged = false;
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("article")).toBeVisible();
  damaged = true;
  update({ articleId: "a2" });
  expect(await screen.findByRole("alert")).toBeVisible();
  damaged = false;
  update({ articleId: "a3" });
  expect(await screen.findByRole("article")).toBeVisible();
  log.mockRestore();
});

test("the article takes the focus from a pane around it, when it opens and later", async () => {
  const pane = document.body.appendChild(document.createElement("div"));
  pane.tabIndex = -1;
  pane.focus();
  showReader({}, {}, {}, pane);
  await screen.findByRole("article");
  expect(surface()).toHaveFocus();
  screen.getByRole("button", { name: "Reading settings" }).focus();
  pane.focus();
  expect(surface()).toHaveFocus();
  pane.remove();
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
