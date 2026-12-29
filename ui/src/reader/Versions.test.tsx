import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, expect, test, vi } from "vitest";
import type { Api, ArticleView, Comparison } from "@/api";
import { createSampleApi } from "@/api/sample";
import { later } from "@/home/testing";
import i18n from "@/i18n";
import { tracksOf } from "@/player/tracks";
import { article, block, image, line, lines, link, p, showReader, text, updated, updatedVersions, waiting, waitingVersions } from "./testing";

beforeAll(() => {
  // For the menu.
  Object.assign(Element.prototype, { hasPointerCapture: () => false, releasePointerCapture: () => {}, scrollIntoView: () => {} });
});
afterEach(async () => {
  vi.restoreAllMocks();
  await i18n.changeLanguage("en");
});

const surface = () => document.querySelector("section")!;
const button = (name: string | RegExp) => screen.findByRole("button", { name });
const click = async (name: string | RegExp) => userEvent.click(await button(name));
const old = (changes: Partial<ArticleView> = {}) =>
  article({ version: "v1", title: "The old title", blocks: [p(text("The old text"))], ...changes });

const fakes = (api: Partial<Api> = {}) => ({
  articleVersions: vi.fn(async () => updatedVersions),
  openVersion: vi.fn(async () => old()),
  compareVersions: vi.fn(async () => lines(line("title", ["=The title"]), line("paragraph", ["=The", "- old", "+ new", "= text"]))),
  showNewest: vi.fn(async () => {}),
  ...api,
}) satisfies Partial<Api>;

const shown = { history: updated, blocks: [p(text("The new text"))] };

/** Stands for Rust, which announces that something changed. */
function articleChanges() {
  let tell = () => {};
  const listen: Api["onArticlesChanged"] = (callback) => {
    tell = callback;
    return () => {};
  };
  /** Also waits until the reader has asked again. */
  const arrive = () => act(async () => {
    tell();
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
  return { listen, tell: () => tell(), arrive };
}

/** Chooses the first version in the menu. */
async function chooseFirst() {
  await click("3 versions");
  await userEvent.click(await screen.findByRole("menuitemradio", { name: /9:12/ }));
}

/** The same, and waits until it is shown. */
async function openFirst() {
  await chooseFirst();
  await screen.findByText("The old text");
}

test("an article with one version shows nothing about versions, and asks for none", async () => {
  const api = fakes();
  showReader({}, api);
  expect(await screen.findByRole("article")).toHaveTextContent(/^The titleThe site$/);
  expect(screen.queryByText(/version|changed|Text updated/)).toBeNull();
  expect(api.articleVersions).not.toHaveBeenCalled();
});

test.each(["auto", "white", "sepia", "night"] as const)("on the background %s, what opens from the reader has its colours", async (background) => {
  const api = createSampleApi();
  const stored = await api.settings();
  showReader(shown, { ...fakes(), settings: async () => ({ ...stored, reader: { ...stored.reader, background } }) });
  const colours = (element: HTMLElement) =>
    ["--background", "--popover", "--popover-foreground", "--accent", "color-scheme"].map((name) => element.style.getPropertyValue(name))
      .concat(element.classList.contains("dark") ? "dark" : "");
  await click("3 versions");
  expect(colours(await screen.findByRole("menu"))).toEqual(colours(surface()));
  await userEvent.keyboard("{Escape}");
  await click("Reading settings");
  const settings = await screen.findByRole("dialog");
  expect(colours(settings)).toEqual(colours(surface()));
  expect(settings.style.getPropertyValue("--popover")).toBe(background === "auto" ? "" : "var(--background)");
  expect(settings.classList.contains("dark")).toBe(background === "night");
});

test("an updated article says when, with what changed and the versions", async () => {
  showReader(shown, fakes());
  expect(await screen.findByText("Text updated December 28, 2:10 PM")).toBeVisible();
  expect(await button("See what changed")).toBeVisible();
  expect(await button("3 versions")).toBeVisible();
});

test("a time in another year has its year", async () => {
  const updatedAt = new Date(2019, 11, 28, 14, 10).toISOString();
  showReader({ history: { ...updated, updatedAt } }, fakes());
  expect(await screen.findByText("Text updated December 28, 2019, 2:10 PM")).toBeVisible();
});

test.each([
  ["es", "Texto actualizado el 28 de diciembre, 14:10", "3 versiones"],
  ["pt", "Texto atualizado em 28 de dezembro, 14:10", "3 versões"],
])("the line is in the language of the app: %s", async (language, updatedText, count) => {
  await i18n.changeLanguage(language);
  showReader({ ...shown, language: "ar" }, fakes());
  const line = await screen.findByText(updatedText);
  expect(line.closest("[lang]")).toHaveAttribute("lang", language);
  expect(await button(count)).toBeVisible();
});

test("the menu has the newest first, with what is known about each, but not that one reads the shown one", async () => {
  showReader(shown, fakes());
  await click("3 versions");
  const menu = await screen.findByRole("menu", { name: "Versions of this article" });
  const items = within(menu).getAllByRole("menuitemradio");
  expect(items.map((item) => item.textContent!.replace(/\s/g, " "))).toEqual([
    "December 28, 2:10 PMNewest", "December 27, 6:40 PM", "December 27, 9:12 AMFirst. You read this one",
  ]);
  expect(items.map((item) => item.getAttribute("aria-checked"))).toEqual(["true", "false", "false"]);
});

test("the menu says where a text is from only when that differs", async () => {
  const articleVersions = async () => [updatedVersions[0]!, { ...updatedVersions[1]!, source: "page" as const }];
  showReader(shown, fakes({ articleVersions }));
  await click("3 versions");
  const items = await screen.findAllByRole("menuitemradio");
  expect(items[0]).toHaveTextContent("Newest. From the feed");
  expect(items[1]).toHaveTextContent("From the page");
});

test("an old version has a bar, its own text, and no actions of the article", async () => {
  const api = fakes();
  showReader(shown, api, { actions: <button>Save</button> });
  await screen.findByRole("article");
  expect(screen.getByRole("button", { name: "Save" })).toBeVisible();
  await openFirst();
  expect(api.openVersion).toHaveBeenCalledWith("a1", "v1");
  expect(screen.getByText("This is the version of December 27, 9:12 AM.")).toBeVisible();
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("The old title");
  expect(screen.getByText("The new text")).not.toBeVisible();
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  expect(screen.getByRole("button", { name: "Reading settings" })).toBeVisible();
  // Said once: by the name of what now has the focus.
  expect(surface()).toHaveFocus();
  expect(surface()).toHaveAccessibleName("This is the version of December 27, 9:12 AM. The old title");
  expect(document.querySelector("[aria-live], [role=status]")).toBeNull();
  await click("Back to the newest");
  expect(screen.getByText("The new text")).toBeVisible();
  expect(screen.queryByText("The old text")).toBeNull();
  expect(screen.getByRole("button", { name: "Save" })).toBeVisible();
  expect(await button("3 versions")).toHaveFocus();
});

test("the version that is shown opens nothing", async () => {
  const api = fakes();
  showReader(shown, api);
  await click("3 versions");
  await userEvent.click((await screen.findAllByRole("menuitemradio"))[0]!);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(api.openVersion).not.toHaveBeenCalled();
});

test("links and pictures of an old version are asked for with that version", async () => {
  const [url, src] = ["https://one.example/", "https://i.example/1"];
  const openLink = vi.fn(async () => {});
  const picture = image(src, "A pier");
  const openVersion = async () => old({ links: [url], images: [src], blocks: [p(text("The old text"), link(url, "go")), picture] });
  showReader({ ...shown, images: [src], blocks: [picture] }, fakes({ openLink, openVersion }));
  const now = (await screen.findByRole("img")).getAttribute("src");
  await chooseFirst();
  await userEvent.click(await screen.findByRole("link", { name: "go" }));
  expect(openLink).toHaveBeenCalledWith("a1", 0, url, "v1");
  expect(screen.getByRole("img").getAttribute("src")).not.toBe(now);
  expect(screen.getByRole("img").getAttribute("src")).toContain("v1");
});

test("an old version is compared with the newest", async () => {
  const api = fakes();
  showReader(shown, api);
  await openFirst();
  await click("Compare with the newest");
  expect(await screen.findByText("What changed from December 27, 9:12 AM to December 28, 2:10 PM")).toBeVisible();
  expect(api.compareVersions).toHaveBeenCalledWith("a1", "v1", null);
  expect(screen.queryByText("The old text")).toBeNull();
});

test.each([
  ["saved", "There is a newer version, from December 28, 2:10 PM. You see the one you saved."],
  ["short", "The newest version, from December 28, 2:10 PM, has much less text. You see the fuller one before it."],
] as const)("a version that waits has a line with its reason: %s", async (why, reason) => {
  const api = fakes({ articleVersions: async () => waitingVersions });
  showReader({ ...shown, history: waiting(why) }, api);
  expect(await screen.findByText(reason)).toBeVisible();
  expect(screen.queryByText(/Text updated/)).toBeNull();
  await click("See what changed");
  // From what is shown to what waits.
  expect(await screen.findByText("What changed from December 27, 9:12 AM to December 28, 2:10 PM")).toBeVisible();
  expect(api.compareVersions).toHaveBeenCalledWith("a1", null, "v3");
});

test("the line about a version that waits stands last, below the tags", async () => {
  showReader({ ...shown, tags: ["Harbour"], history: waiting("saved") }, fakes());
  const line = await screen.findByText(/^There is a newer version/);
  expect(screen.getByText("Harbour").compareDocumentPosition(line)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
});

test("while one waits, the way back from a version is to the article, not to the newest", async () => {
  const openVersion = async () => old({ version: "v3" });
  showReader({ ...shown, history: waiting("saved") }, fakes({ articleVersions: async () => waitingVersions, openVersion }));
  await click("2 versions");
  await userEvent.click(await screen.findByRole("menuitemradio", { name: /Newest/ }));
  await screen.findByText("The old text");
  expect(screen.queryByRole("button", { name: /the newest/ })).toBeNull();
  await click("Back to the article");
  expect(screen.getByText("The new text")).toBeVisible();
});

test("Show the newest asks once, and the article then shows it", async () => {
  let history = waiting("saved");
  const changes = articleChanges();
  const showNewest = vi.fn(async () => {
    history = updated;
    changes.tell();
  });
  showReader({}, fakes({
    openArticle: async () => article({ history }),
    onArticlesChanged: changes.listen,
    showNewest,
  }));
  await click("Show the newest");
  expect(await screen.findByText(/^Text updated/)).toBeVisible();
  expect(showNewest.mock.calls).toEqual([["a1"]]);
  // The button is gone, and the keyboard can still scroll.
  expect(surface()).toHaveFocus();
});

test.each(["articleVersions", "openVersion", "compareVersions", "showNewest"] as const)("when %s fails, the article stays and a message says so", async (name) => {
  const api = fakes({ [name]: () => Promise.reject("storage") });
  showReader({ ...shown, history: name === "showNewest" ? waiting("saved") : updated }, api);
  if (name === "articleVersions") await click("3 versions");
  else if (name === "compareVersions") await click("See what changed");
  else if (name === "showNewest") await click("Show the newest");
  else await chooseFirst();
  expect(await screen.findByRole("alert")).toHaveTextContent("The version could not be loaded. Try again.");
  expect(screen.getByText("The new text")).toBeVisible();
});

test("a version that cannot be drawn says so, and the way back works", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const openVersion = async () => {
    const view = old();
    Object.defineProperty(view, "title", { get: () => { throw new Error("damaged"); } });
    return view;
  };
  showReader(shown, fakes({ openVersion }));
  await chooseFirst();
  expect(await screen.findByRole("alert")).toHaveTextContent("could not be loaded");
  await click("Back to the newest");
  expect(screen.getByText("The new text")).toBeVisible();
});

test("Escape closes one thing at a time", async () => {
  const rest = vi.fn();
  const onKey = (event: KeyboardEvent) => event.key === "Escape" && !event.defaultPrevented && rest();
  window.addEventListener("keydown", onKey);
  showReader(shown, fakes());
  await openFirst();
  await userEvent.keyboard("{Escape}");
  expect(screen.getByText("The new text")).toBeVisible();
  await click("3 versions");
  await screen.findByRole("menu");
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("menu")).toBeNull();
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByText(/^What changed from/)).toBeNull();
  expect(await button("See what changed")).toHaveFocus();
  // Only this one is left for the article.
  expect(rest).not.toHaveBeenCalled();
  await userEvent.keyboard("{Escape}");
  expect(rest).toHaveBeenCalledOnce();
  window.removeEventListener("keydown", onKey);
});

test("the place in the text is kept, also when text arrived above it", async () => {
  // Each paragraph is 100 pixels high, and nothing else has a height.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const all = [...document.querySelectorAll("article p")].filter((one) => !one.closest("[hidden]"));
    const inside = all.filter((one) => this.contains(one));
    const top = all.indexOf(inside[0]!) * 100 - surface().scrollTop;
    return inside.length ? new DOMRect(0, top, 600, inside.length * 100) : new DOMRect();
  });
  const paragraphs = Array.from({ length: 6 }, (_, i) => p(text(`paragraph ${i}`)));
  let blocks = paragraphs;
  const changes = articleChanges();
  showReader({}, fakes({
    openArticle: async () => article({ ...shown, blocks }),
    onArticlesChanged: changes.listen,
  }));
  const see = await button("See what changed");
  for (const [arrives, place] of [[0, 250], [3, 550]] as const) {
    surface().scrollTop = 250;
    await userEvent.click(see);
    await screen.findByText(/^What changed from/);
    expect(surface().scrollTop).toBe(0);
    blocks = [...Array.from({ length: arrives }, (_, i) => p(text(`above ${i}`))), ...paragraphs];
    await changes.arrive();
    expect(surface().scrollTop).toBe(0);
    await click("Close comparison");
    expect(surface().scrollTop).toBe(place);
  }
});

test("an article that changes does not move an open comparison, and its line comes after closing", async () => {
  let history = { ...updated, count: 3 };
  const changes = articleChanges();
  showReader({}, fakes({
    openArticle: async () => article({ history, blocks: [p(text(`Text ${history.count}`))] }),
    onArticlesChanged: changes.listen,
  }));
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  const shownNow = () => screen.getByRole("article").textContent;
  const before = shownNow();
  history = { ...updated, count: 4 };
  await changes.arrive();
  expect(shownNow()).toBe(before);
  await click("Close comparison");
  expect(screen.getByText("Text 4")).toBeVisible();
  expect(await button("4 versions")).toBeVisible();
});

test("another article closes the version, and a late answer opens nothing", async () => {
  let answer: (view: ArticleView) => void;
  const openVersion = vi.fn(() => new Promise<ArticleView>((resolve) => (answer = resolve)));
  const { update } = showReader({}, fakes({ openVersion, openArticle: async (id) => article({ ...shown, id, title: `Title ${id}` }) }));
  await screen.findByRole("heading", { name: "Title a1" });
  await chooseFirst();
  update({ articleId: "a2" });
  await screen.findByRole("heading", { name: "Title a2" });
  await act(async () => answer!(old()));
  expect(screen.queryByText("The old text")).toBeNull();
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  update({ articleId: "a1" });
  expect(await screen.findByRole("heading", { name: "Title a1" })).toBeVisible();
  expect(screen.queryByText(/^What changed from/)).toBeNull();
});

test("a field that has the focus keeps it, and its Escape", async () => {
  showReader(shown, fakes());
  await openFirst();
  const field = document.body.appendChild(document.createElement("input"));
  field.focus();
  fireEvent.keyDown(field, { key: "Escape" });
  expect(screen.getByText("The old text")).toBeVisible();
  expect(field).toHaveFocus();
  field.remove();
  // Another shortcut.
  fireEvent.keyDown(document.body, { key: "Escape", shiftKey: true });
  expect(screen.getByText("The old text")).toBeVisible();
});

test("what was opened last is what the article is compared with from then on", async () => {
  let compareWith = "v2";
  const api = fakes({
    openArticle: async () => article({ ...shown, history: { ...updated, compareWith } }),
    // As Rust, which remembers that it was read, and announces nothing.
    openVersion: vi.fn(async (_id: string, version: string) => {
      compareWith = version;
      return old();
    }),
  });
  showReader({}, api);
  await openFirst();
  await click("Back to the newest");
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  expect(api.compareVersions).toHaveBeenCalledWith("a1", "v1", null);
});

test("a comparison that a newer one replaced is no error", async () => {
  const first = later<Comparison>();
  const compareVersions = vi.fn()
    .mockImplementationOnce(() => first.promise)
    .mockImplementationOnce(async () => {
      first.reject("unknown");
      return lines(line("paragraph", ["=The", "+ second", "= answer"]));
    });
  showReader(shown, fakes({ compareVersions }));
  await click("See what changed");
  await click("See what changed");
  expect(await screen.findByText("second")).toBeVisible();
  expect(compareVersions).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a comparison has no links and asks for no pictures", async () => {
  const src = "https://i.example/1";
  const picture = image(src, "A pier");
  showReader({ ...shown, images: [src], links: ["https://one.example/"], blocks: [p(link("https://one.example/", "go")), picture] }, fakes());
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  expect(screen.queryByRole("link")).toBeNull();
  expect(screen.queryByRole("img")).toBeNull();
});

test("a page that failed beside a saved text says so, together with the text that waits", async () => {
  showReader({ ...shown, saved: true, pageError: "other_page", missing: "update", history: waiting("saved") }, fakes());
  expect(await screen.findByText(/^This may be an older version/)).toBeVisible();
  expect(screen.getByText(/^There is a newer version/)).toBeVisible();
  expect(screen.getByText("The new text")).toBeVisible();
});

test("an old version has no sound to play, only the blocks that say there was some", () => {
  const audio = block({ Audio: {} });
  expect(tracksOf(article({ blocks: [audio], media: ["0000000a"] })).size).toBe(1);
  expect(tracksOf(old({ blocks: [audio], media: [], episode: null })).size).toBe(0);
});

test("an answer that comes after something else was asked for changes nothing", async () => {
  const slow = later<ArticleView>();
  showReader(shown, fakes({ openVersion: () => slow.promise }));
  await chooseFirst();
  await click("See what changed");
  await screen.findByText(/^What changed from/);
  await act(async () => slow.resolve(old()));
  expect(screen.getByText(/^What changed from/)).toBeVisible();
  expect(screen.queryByText("The old text")).toBeNull();
});

test("the message about a version that could not be loaded goes with the way back", async () => {
  const compareVersions = () => Promise.reject("storage");
  showReader(shown, fakes({ compareVersions }));
  await openFirst();
  await click("Compare with the newest");
  expect(await screen.findByRole("alert")).toHaveTextContent("could not be loaded");
  await click("Back to the newest");
  expect(screen.queryByRole("alert")).toBeNull();
});

test.each([
  ["goes", article().history],
  ["moves", waiting("saved")],
])("when the line %s while its menu is open, the focus stays in the reader", async (_what, after) => {
  let history = shown.history;
  const changes = articleChanges();
  showReader({}, fakes({ openArticle: async () => article({ ...shown, history }), onArticlesChanged: changes.listen }));
  await click("3 versions");
  await screen.findByRole("menu");
  history = after;
  await changes.arrive();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(surface().contains(document.activeElement)).toBe(true);
});

test("an open menu shows the versions as they are now", async () => {
  let history = shown.history;
  let versions = updatedVersions;
  const changes = articleChanges();
  const api = fakes({
    openArticle: async () => article({ ...shown, history }), articleVersions: vi.fn(async () => versions), onArticlesChanged: changes.listen,
  });
  showReader({}, api);
  await click("3 versions");
  expect(await screen.findAllByRole("menuitemradio")).toHaveLength(3);
  // What was shown until now has an ID.
  versions = [{ ...updatedVersions[0]!, seenAt: new Date().toISOString() }, { ...updatedVersions[0]!, id: "v3", isNewest: false }, ...updatedVersions.slice(1)];
  history = { ...updated, count: 4 };
  await changes.arrive();
  const items = await screen.findAllByRole("menuitemradio");
  expect(items).toHaveLength(4);
  await userEvent.click(items[1]!);
  expect(api.openVersion).toHaveBeenCalledWith("a1", "v3");
});

test("a list that comes after the menu was closed does not open it again", async () => {
  let history = shown.history;
  const slow = later<typeof updatedVersions>();
  const changes = articleChanges();
  const articleVersions = vi.fn(() => slow.promise).mockResolvedValueOnce(updatedVersions);
  showReader({}, fakes({ openArticle: async () => article({ ...shown, history }), articleVersions, onArticlesChanged: changes.listen }));
  await click("3 versions");
  await screen.findByRole("menu");
  history = { ...updated, count: 4 };
  await changes.arrive();
  await userEvent.keyboard("{Escape}");
  await act(async () => slow.resolve(updatedVersions));
  expect(articleVersions).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("menu")).toBeNull();
});

test("a focused link stays clear of the toolbar, however many rows it has", async () => {
  let measure = () => {};
  vi.stubGlobal("ResizeObserver", class {
    constructor(notify: () => void) { measure = notify; }
    observe() {} unobserve() {} disconnect() {}
  });
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(480);
  showReader(shown, fakes());
  await screen.findByRole("article");
  const toolbar = surface().firstElementChild as HTMLElement;
  for (const height of [49, 159]) {
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(height);
    measure();
    expect(parseInt(surface().style.scrollPaddingTop)).toBeGreaterThan(height);
    expect(toolbar.style.position).toBe("");
  }
  // It would take more than a third of the pane, so it scrolls away with the text, and covers no link.
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(161);
  measure();
  expect(toolbar.style.position).toBe("relative");
  expect(parseInt(surface().style.scrollPaddingTop)).toBeLessThan(49);
});
