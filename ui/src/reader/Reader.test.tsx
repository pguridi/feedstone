import { act, fireEvent, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { Api, ArticleView, ErrorCode, PageError } from "@/api";
import i18n from "@/i18n";
import { article, block, image, link, p, showReader, text } from "./testing";

afterEach(async () => {
  vi.restoreAllMocks();
  await i18n.changeLanguage("en");
});

const surface = () => screen.getByRole("article").closest("section")!;

/** An API whose answers arrive when the test says so. */
function slowArticles() {
  const waiting = new Map<string, { resolve: (view: ArticleView) => void; reject: (code: ErrorCode) => void }>();
  const openArticle: Api["openArticle"] = (id) =>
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

test("a post without a title is still named, for those who do not see it", async () => {
  showReader({ title: "" });
  expect(await screen.findByRole("heading", { level: 1, name: "Untitled" })).toHaveClass("sr-only");
  expect(screen.getByRole("region", { name: "Untitled" })).toBeVisible();
});

test("a post without a title is called by its first words, as in the lists", async () => {
  showReader({ title: "", opening: "The boats are back." });
  const name = "The boats are back.";
  expect(await screen.findByRole("heading", { level: 1, name })).toHaveClass("sr-only");
  expect(screen.getByRole("region", { name })).toBeVisible();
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

test.each<[PageError, RegExp]>([
  ["network", /the site could not be reached/],
  ["timeout", /the site could not be reached/],
  ["not_found", /its page no longer exists/],
  ["refused", /the site did not provide it/],
  ["not_a_feed", /the site did not provide it/],
  ["too_large", /its page is too large/],
  ["home_page", /its home page instead/],
  ["other_page", /another page instead/],
  ["not_a_page", /a file, such as a PDF/],
  ["subscribers_only", /^The full article is only for subscribers of the site\.$/],
  ["storage", /^The full article could not be loaded\.$/],
  // From a newer version of Rust.
  ["something_new" as PageError, /^The full article could not be loaded\.$/],
])("when the full page fails with %s, a line under the title says why, and the text stays", async (pageError, reason) => {
  const openOriginal = vi.fn(async () => {});
  showReader({ isExcerpt: true, missing: "article", pageError, blocks: [p(text("the excerpt"))] }, { openOriginal });
  const line = await screen.findByText(reason);
  expect(line.closest("header")).toContainElement(screen.getByRole("heading", { name: "The title" }));
  expect(screen.getByText("the excerpt")).toBeVisible();
  // It is quiet, and says it once.
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByText(/only an excerpt/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Open the original page" }));
  expect(openOriginal).toHaveBeenCalledWith("a1");
});

test.each([
  ["es", "Falta el artículo completo: su página ya no existe."],
  ["pt", "Falta o artigo completo: a página dele não existe mais."],
])("the reason is in the language of the app: %s", async (language, reason) => {
  await i18n.changeLanguage(language);
  showReader({ isExcerpt: true, missing: "article", pageError: "not_found" });
  expect(await screen.findByText(reason)).toBeVisible();
});

const noPictures = "The pictures of this article could not be loaded";

test.each<[PageError, string]>([
  ["network", `${noPictures}: the site could not be reached.`],
  ["not_found", `${noPictures}: its page no longer exists.`],
  ["refused", `${noPictures}: the site did not provide its page.`],
  ["too_large", `${noPictures}: its page is too large.`],
  ["home_page", `${noPictures}: the site showed its home page instead.`],
  ["other_page", `${noPictures}: the site showed another page instead, perhaps one to sign in.`],
  ["not_a_page", `${noPictures}: the link leads to a file, such as a PDF.`],
  ["subscribers_only", `${noPictures}: its page is only for subscribers of the site.`],
  ["server", `${noPictures}.`],
])("when only the pictures are missing because of %s, the line says that and offers the original", async (pageError, reason) => {
  const openOriginal = vi.fn(async () => {});
  const blocks = [p(text("the whole text"))];
  showReader({ pageError, missing: "pictures", wordCount: 1000, blocks }, { openOriginal });
  expect((await screen.findByText(reason)).closest("header")).not.toBeNull();
  expect(screen.queryByText(/full article|excerpt/)).toBeNull();
  expect(screen.getByText("the whole text")).toBeVisible();
  expect(screen.getByText("5 min read")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Open the original page" }));
  expect(openOriginal).toHaveBeenCalledWith("a1");
});

test.each([
  ["es", "No se pudieron cargar las imágenes de este artículo: su página ya no existe."],
  ["pt", "Não foi possível carregar as imagens deste artigo: a página dele não existe mais."],
])("missing pictures are told in the language of the app: %s", async (language, reason) => {
  await i18n.changeLanguage(language);
  showReader({ pageError: "not_found", missing: "pictures" });
  expect(await screen.findByText(reason)).toBeVisible();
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

test("a word of a title that is too long for a narrow pane gets a hyphen", async () => {
  showReader({});
  expect(await screen.findByRole("heading", { level: 1 })).toHaveClass("@max-[20em]:hyphens-auto");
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

/** An article on the screen that Rust announces changes of, or with `event` new pictures. */
async function live(shown: Partial<ArticleView>, event: "onArticlesChanged" | "onPicturesChanged" = "onArticlesChanged") {
  let changed = () => {};
  const stop = vi.fn();
  const slow = slowArticles();
  const openArticle = vi.fn(slow.openArticle);
  const listen = (callback: () => void) => {
    changed = callback;
    return stop;
  };
  const view = showReader({}, { openArticle, [event]: listen });
  await slow.answer("a1", shown);
  return { ...view, ...slow, openArticle, stop, changed: () => act(() => changed()) };
}

test("changes ask for the article once at a time, and once more after the last", async () => {
  const { openArticle, changed, answer, unmount, stop } = await live({ blocks: [p(text("old"))] });
  for (let i = 0; i < 5; i++) await changed();
  expect(openArticle).toHaveBeenCalledTimes(2);
  // Nothing says that it loads.
  expect(screen.getByText("old")).toBeVisible();
  expect(screen.queryByRole("status")).toBeNull();
  await answer("a1", { blocks: [p(text("new"))] });
  expect(screen.getByText("new")).toBeVisible();
  expect(openArticle).toHaveBeenCalledTimes(3);
  await answer("a1", { blocks: [p(text("newest"))] });
  expect(screen.getByText("newest")).toBeVisible();
  expect(openArticle).toHaveBeenCalledTimes(3);
  unmount();
  expect(stop).toHaveBeenCalledOnce();
});

test("a new icon of its site is shown, without asking for the page again", async () => {
  const { openArticle, changed, answer, unmount, stop } = await live({ icon: null }, "onPicturesChanged");
  expect(document.querySelector("img[data-icon]")).toBeNull();
  await changed();
  await answer("a1", { icon: "a".repeat(64) });
  expect(document.querySelector("img[data-icon]")).toBeInTheDocument();
  expect(openArticle.mock.calls).toEqual([["a1", true], ["a1", false]]);
  unmount();
  expect(stop).toHaveBeenCalledOnce();
});

test("only the user asks for a page again, not a change", async () => {
  const failed = { blocks: [p(text("text"))], pageError: "refused" as const };
  const { openArticle, changed, answer, update } = await live(failed);
  await changed();
  await answer("a1", failed);
  update({ articleId: "a2" });
  await answer("a2", failed);
  expect(openArticle.mock.calls).toEqual([["a1", true], ["a1", false], ["a2", true]]);
});

test("the full page brings its own picture, not that of the excerpt", async () => {
  const picture = (src: string) => ({ images: [src], blocks: [image(src, "A pier")] });
  const { changed, answer } = await live(picture("https://a.example/thumb.png"));
  const thumb = screen.getByRole("img").getAttribute("src");
  await changed();
  await answer("a1", picture("https://a.example/hero.png"));
  expect(screen.getByRole("img").getAttribute("src")).not.toBe(thumb);
});

test("a picture that came too late for the old article is tried again in the new one", async () => {
  const src = "https://a.example/pier.png";
  const blocks = [image(src, "A pier")];
  const { changed, answer } = await live({ blocks, images: [src] });
  fireEvent.error(screen.getByRole("img"));
  expect(screen.queryByRole("img")).toBeNull();
  await changed();
  await answer("a1", { blocks, images: ["https://a.example/new.png", src] });
  expect(screen.getByRole("img").getAttribute("src")).toContain("/a1/1/");
});

test("the same answer changes nothing, and a failure keeps the article", async () => {
  const shown = { blocks: [p(text("text"))] };
  const { changed, answer, fail } = await live(shown);
  const seen = new MutationObserver(() => {});
  seen.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  await changed();
  await answer("a1", structuredClone(shown));
  await changed();
  await fail("a1");
  expect(seen.takeRecords()).toEqual([]);
});

test("the full article keeps the focus and the selection", async () => {
  const url = "https://one.example/";
  const { changed, answer } = await live({ links: [url], blocks: [p(link(url, "go")), p(text("The text begins…"))] });
  const focused = screen.getByRole("link");
  act(() => focused.focus());
  const words = screen.getByText("The text begins…").firstChild!;
  getSelection()!.setBaseAndExtent(words, 4, words, 8);
  await changed();
  await answer("a1", {
    links: ["https://new.example/", url],
    blocks: [p(link("https://new.example/", "before")), p(link(url, "go")), p(text("The text begins and goes on."))],
  });
  expect(screen.getByText("The text begins and goes on.")).toBeVisible();
  expect(focused).toHaveFocus();
  expect(focused).toHaveTextContent("go");
  expect(getSelection()!.toString()).toBe("text");
  // When what had the focus is gone, the keyboard can still scroll.
  await changed();
  await answer("a1", { blocks: [p(text("other"))] });
  expect(surface()).toHaveFocus();
});

test.each([
  ["in the middle, the text stays where it is", 250, 550],
  ["at the top, it stays at the top", 0, 0],
])("when text arrives above: %s", async (_name, from, to) => {
  // Each paragraph is 100 pixels high, and nothing else has a height.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const all = [...document.querySelectorAll("article p")];
    const inside = all.filter((one) => this.contains(one));
    const top = all.indexOf(inside[0]!) * 100 - document.querySelector("section")!.scrollTop;
    return inside.length ? new DOMRect(0, top, 600, inside.length * 100) : new DOMRect();
  });
  const old = Array.from({ length: 6 }, (_, i) => p(text(`old ${i}`)));
  const { changed, answer } = await live({ blocks: old });
  surface().scrollTop = from;
  await changed();
  await answer("a1", { blocks: [...["a", "b", "c"].map((name) => p(text(name))), ...old] });
  expect(screen.getByText("a")).toBeVisible();
  expect(surface().scrollTop).toBe(to);
});

test("an article that is too deep to draw gives way to a good version when it arrives", async () => {
  let blocks = [p(text("deep"))];
  for (let i = 0; i < 30_000; i++) blocks = [block({ Quote: { blocks } })];
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { changed, answer } = await live({ blocks });
  expect(screen.getByRole("alert")).toHaveTextContent("could not be opened");
  await changed();
  await answer("a1", { blocks });
  expect(screen.getByRole("alert")).toBeVisible();
  await changed();
  await answer("a1", { blocks: [p(text("good"))] });
  expect(screen.getByText("good")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

/** Data that the types rule out, as from another version. */
const broken = (value: unknown) => value as never;

test("what is not known or has the wrong type is left out, and the rest is shown", async () => {
  const url = "https://one.example/";
  const openLink = vi.fn(async () => {});
  showReader({
    authors: broken([{ name: "x" }, "Ines Holt"]), tags: broken(null), site: broken(7),
    pageError: broken({}), published: "not a date", updated: broken({}), wordCount: broken("many"), language: broken(5),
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
  expect(openLink).toHaveBeenCalledWith("a1", 1, url, null);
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

test("the icon of the site stands before its name, and only the name is heard", async () => {
  showReader({ site: "Harbour Weekly", authors: ["Ines Falk"], icon: "a".repeat(64) });
  const site = await screen.findByText("Harbour Weekly");
  const icon = document.querySelector("header [data-icon]")!;
  expect(icon.compareDocumentPosition(site)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(icon).toHaveAttribute("aria-hidden", "true");
  expect(icon).toHaveAttribute("alt", "");
});

test("a page without an icon has the letter of its site, and one without a name has none", async () => {
  const { unmount } = showReader({ site: "Harbour Weekly" });
  await screen.findByRole("article");
  expect(document.querySelector("header [data-icon]")).toHaveAttribute("data-letter", "H");
  unmount();
  showReader({ site: "" });
  await screen.findByRole("article");
  expect(document.querySelector("[data-icon]")).toBeNull();
});
