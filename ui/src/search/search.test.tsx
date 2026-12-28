import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api, SearchPage } from "../api";
import { createSampleApi } from "../api/sample";
import {
  announce, card, goHome, goSearch, home, later, manyArticles, manyCards, opened, openMenu, openReader, pass, press, ready, rows, scroller, selectedRow, setUpBrowser, showMain,
} from "../home/testing";
import i18n from "../i18n";

setUpBrowser();

const field = () => screen.getByRole<HTMLInputElement>("searchbox");
const found = (items: SearchPage["items"], changes: Partial<SearchPage> = {}): SearchPage => ({
  items, next: null, indexing: false, ...changes,
});
/** Types at once, and lets the pause pass that a search waits for. */
async function searchFor(text: string) {
  fireEvent.change(field(), { target: { value: text } });
  await act(() => new Promise((resolve) => setTimeout(resolve, 220)));
}

async function showSearch(changes: Partial<Api> = {}, layout = "one_list", base = createSampleApi()) {
  const shown = showMain(changes, layout, base);
  await ready(shown.api);
  await shown.user.keyboard("/");
  return shown;
}

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test("/ opens Search with the focus in its field, from a list and from an article", async () => {
    const { user } = await showSearch({}, layout);
    expect(field()).toHaveFocus();
    expect(field()).toHaveValue("");
    expect(screen.getByRole("heading", { level: 1, name: "Search" })).toBeInTheDocument();
    await user.click(goHome());
    await user.keyboard("{Enter}");
    await openReader();
    await user.keyboard("/");
    expect(opened()).toBeNull();
    expect(field()).toHaveFocus();
    // There it is a character like any other.
    await user.keyboard("a/b");
    expect(field()).toHaveValue("a/b");
  });

  test("the menu of commands and the sidebar open it too", async () => {
    const { api, user } = showMain({}, layout);
    await ready(api);
    await user.keyboard(openMenu);
    await user.keyboard("search{Enter}");
    await waitFor(() => expect(field()).toHaveFocus());
    await user.click(goHome());
    await user.click(goSearch());
    expect(field()).toHaveFocus();
  });

  test("J, K, Enter, E and S work in the results, and Escape goes back step by step", async () => {
    const base = createSampleApi(manyArticles(5));
    const { user } = await showSearch({}, layout, base);
    await searchFor("article number");
    expect(rows()).toHaveLength(5);
    expect(field()).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(selectedRow()).toHaveFocus();
    expect(selectedRow()).toHaveTextContent("Article number 0");
    await user.keyboard("jjk");
    expect(selectedRow()).toHaveTextContent("Article number 1");
    await user.keyboard("s");
    expect((await base.saved(null)).items.map(({ id }) => id)).toEqual(["many-1"]);
    await user.keyboard("e");
    expect(selectedRow()).toHaveTextContent("Article number 2");
    // Search also finds what is done.
    expect(rows()).toHaveLength(5);
    expect((await base.home(null)).priority.map(({ id }) => id)).not.toContain("many-1");
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { level: 1, name: "Article number 2" })).toBeVisible();
    await user.keyboard("{Escape}");
    expect(opened()).toBeNull();
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(field()).toHaveFocus();
    expect(field()).toHaveValue("article number");
    await user.keyboard("{Escape}");
    expect(field()).toHaveValue("article number");
  });

  test("the text and the place are kept when coming back", async () => {
    const { user } = await showSearch({}, layout, createSampleApi(manyArticles(60)));
    await searchFor("article");
    await user.keyboard("{ArrowDown}");
    press("j", 30);
    expect(selectedRow()).toHaveTextContent("Article number 30");
    await user.click(goHome());
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Article number 0"));
    await user.click(goSearch());
    expect(field()).toHaveValue("article");
    expect(field()).toHaveFocus();
    expect(selectedRow()).toHaveTextContent("Article number 30");
    expect(scroller().scrollTop).toBeGreaterThan(500);
  });
});

test("a search waits until typing stops for 200 ms", async () => {
  const search = vi.fn(async () => found([card("a")]));
  await showSearch({ search });
  vi.useFakeTimers();
  const type = (value: string) => fireEvent.change(field(), { target: { value } });
  type("r");
  await pass(150);
  type("ru");
  await pass(199);
  expect(search).not.toHaveBeenCalled();
  await pass(1);
  expect(search).toHaveBeenCalledExactlyOnceWith("ru", null);
  // Spaces around it change nothing.
  type("ru ");
  await pass(300);
  expect(search).toHaveBeenCalledOnce();
  // Without words there is nothing to ask.
  type("  ");
  await pass(300);
  expect(search).toHaveBeenCalledOnce();
  expect(rows()).toHaveLength(0);
});

test("Enter searches at once, and the first result then has the focus", async () => {
  const answer = later<SearchPage>();
  const search = vi.fn(() => answer.promise);
  const { user } = await showSearch({ search });
  await user.keyboard("rust{Enter}");
  expect(search).toHaveBeenCalledExactlyOnceWith("rust", null);
  await act(async () => answer.resolve(found(manyCards(3))));
  expect(selectedRow()).toHaveTextContent("Title 0");
  expect(selectedRow()).toHaveFocus();
});

test("typing goes on undisturbed when the results of before arrive", async () => {
  const answer = later<SearchPage>();
  const { user } = await showSearch({ search: () => answer.promise });
  await user.keyboard("rust{Enter}");
  await user.keyboard("y");
  await act(async () => answer.resolve(found(manyCards(3))));
  await user.keyboard("!");
  expect(field()).toHaveFocus();
  expect(field()).toHaveValue("rusty!");
});

test("an older answer never replaces a newer one", async () => {
  const answers: Record<string, ReturnType<typeof later<SearchPage>>> = { old: later(), new: later() };
  await showSearch({ search: (query) => answers[query]!.promise });
  await searchFor("old");
  await searchFor("new");
  await act(async () => answers.new!.resolve(found([card("new")])));
  expect(rows()).toHaveLength(1);
  await act(async () => answers.old!.resolve(found([card("old")])));
  expect(screen.getByText("Title new")).toBeVisible();
  expect(screen.queryByText("Title old")).toBeNull();
});

test("a failure of an older search is not shown", async () => {
  const old = later<SearchPage>();
  await showSearch({ search: (query) => (query === "old" ? old.promise : Promise.resolve(found([card("new")]))) });
  await searchFor("old");
  await searchFor("new");
  await act(async () => old.reject("unknown"));
  expect(screen.getByText("Title new")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("another search starts at its first result, and loads its own pages", async () => {
  const search = vi.fn(async (query: string, cursor: string | null) =>
    cursor ? found(manyCards(5, `${query} more `)) : found(manyCards(40, `${query} `), { next: `after ${query}` }));
  const { user } = await showSearch({ search });
  await searchFor("one");
  await user.keyboard("{ArrowDown}");
  press("j", 20);
  await searchFor("two");
  expect(selectedRow()).toHaveTextContent("Title two 0");
  await user.keyboard("{ArrowDown}");
  press("j", 39);
  await waitFor(() => expect(search).toHaveBeenLastCalledWith("two", "after two"));
  press("j", 1);
  await waitFor(() => expect(selectedRow()).toHaveTextContent("Title two more 0"));
});

test("typing beside an open article keeps it the current one", async () => {
  const base = createSampleApi(manyArticles(5));
  const setDone = vi.fn(base.setDone);
  const { user } = await showSearch({ setDone }, "three_panes", base);
  await searchFor("article number");
  await user.keyboard("{Enter}jj{Enter}");
  await screen.findByRole("heading", { level: 1, name: "Article number 2" });
  await user.click(field());
  await searchFor("zzzz");
  expect(screen.getByRole("heading", { level: 1, name: "Article number 2" })).toBeInTheDocument();
  await user.click(within(await openReader()).getByRole("button", { name: "Done" }));
  expect(setDone).toHaveBeenCalledExactlyOnceWith("many-2", true);
});

test.each([
  ["en", "Search your articles", "No articles found", "The search did not work", "Older articles are still being prepared"],
  ["es", "Busca en tus artículos", "No se encontraron artículos", "La búsqueda no funcionó", "Todavía se están preparando"],
  ["pt", "Busque nos seus artigos", "Nenhum artigo encontrado", "A busca não funcionou", "Artigos mais antigos ainda estão"],
])("empty, no results, failed and still indexing have a text in %s", async (language, empty, none, failed, indexing) => {
  await i18n.changeLanguage(language);
  const search = vi.fn<Api["search"]>(async () => found([]));
  const { user } = await showSearch({ search });
  expect(screen.getByText(new RegExp(`^${empty}$`))).toBeVisible();
  await searchFor("a");
  expect(screen.getByText(new RegExp(none))).toBeVisible();
  search.mockRejectedValueOnce("storage");
  await searchFor("b");
  expect(screen.getByRole("alert")).toHaveTextContent(failed);
  search.mockResolvedValue(found([card("x")], { indexing: true }));
  await user.click(within(screen.getByRole("main")).getByRole("button", { name: i18n.t("home.try_again") }));
  expect(await screen.findByText("Title x")).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent(indexing);
});

test("a search that is still indexing says so without results too, and stops saying it", async () => {
  let indexing = true;
  const { api } = await showSearch({ search: async () => found([], { indexing }) });
  await searchFor("a");
  expect(screen.getByText(/No articles found/)).toBeVisible();
  expect(screen.getByText(/still being prepared/)).toBeVisible();
  indexing = false;
  await announce(api);
  expect(screen.queryByText(/still being prepared/)).toBeNull();
  expect(field()).toHaveFocus();
});

test("what is typed is ordinary text", async () => {
  const text = "<img src=x onerror=alert(1)> \" OR * NEAR(";
  const search = vi.fn(async () => found([]));
  await showSearch({ search });
  await searchFor(text);
  expect(search).toHaveBeenCalledWith(text, null);
  expect(document.querySelector("img")).toBeNull();
});

test("Home is as before after a search", async () => {
  const { api, user } = await showSearch({ home: async () => home({ rest: manyCards(3) }) });
  await searchFor("rust");
  await user.click(goHome());
  await waitFor(() => expect(rows()).toHaveLength(3));
  await announce(api);
  expect(rows()).toHaveLength(3);
  expect(screen.queryByRole("searchbox")).toBeNull();
});

test.each([
  ["the first search", ""],
  ["a search after one without results", "zzzz"],
])("%s does not say that nothing was found while it runs", async (_, before) => {
  const answer = later<SearchPage>();
  await showSearch({ search: async (query) => (query === "rust" ? answer.promise : found([])) });
  if (before) await searchFor(before);
  await searchFor("rust");
  expect(screen.queryByText(/No articles found/)).toBeNull();
  await act(async () => answer.resolve(found([])));
  expect(screen.getByText(/No articles found/)).toBeVisible();
});

test("an undo from another list does not take the focus while typing", async () => {
  const { user } = await showSearch({}, "one_list", createSampleApi(manyArticles(3)));
  await user.click(goHome());
  await user.keyboard("e");
  await user.keyboard("/");
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await user.click(field());
  await searchFor("article number 0");
  expect(rows()).toHaveLength(1);
  expect(field()).toHaveFocus();
});

test("Enter tries a failed search again", async () => {
  const search = vi.fn<Api["search"]>(async () => found([card("x")])).mockRejectedValueOnce("storage");
  const { user } = await showSearch({ search });
  await searchFor("rust");
  expect(screen.getByRole("alert")).toBeVisible();
  await user.keyboard("{Enter}");
  expect(await screen.findByText("Title x", {}, { timeout: 1000 })).toBeVisible();
  expect(search).toHaveBeenCalledTimes(2);
  expect(selectedRow()).toHaveFocus();
});

test("the Enter that ends a composition in WebKit does not search", async () => {
  const search = vi.fn(async () => found([]));
  await showSearch({ search });
  fireEvent.change(field(), { target: { value: "日本" } });
  // It comes after the composition, with the code of a key that the input method used.
  fireEvent.keyDown(field(), { key: "Enter", keyCode: 229 });
  expect(search).not.toHaveBeenCalled();
  expect(field()).toHaveFocus();
});

test("a search does not ask for the feeds, which it has no use for", async () => {
  const base = createSampleApi();
  const feeds = vi.fn(base.feeds);
  await showSearch({ feeds }, "one_list", base);
  feeds.mockClear();
  await searchFor("rust");
  expect(rows().length).toBeGreaterThan(0);
  expect(feeds).not.toHaveBeenCalled();
});

describe.each(["one_list", "three_panes"])("with results from before, in %s", (layout) => {
  test.each([
    ["the key", "/"],
    ["the menu of commands", `${openMenu}search{Enter}`],
  ])("%s gives the focus to the field, and typing changes no article", async (_, keys) => {
    const base = createSampleApi(manyArticles(3));
    const [setDone, setSaved] = [vi.fn(base.setDone), vi.fn(base.setSaved)];
    const { user } = await showSearch({ setDone, setSaved }, layout, base);
    await searchFor("article");
    await user.keyboard(`${openMenu}home{Enter}`);
    await waitFor(() => expect(screen.queryByRole("searchbox")).toBeNull());
    await user.keyboard(keys);
    await waitFor(() => expect(field()).toHaveFocus());
    await user.keyboard("sew");
    expect(field()).toHaveValue("sew");
    expect(setDone).not.toHaveBeenCalled();
    expect(setSaved).not.toHaveBeenCalled();
  });
});

test("Enter twice in a slow search does not open a result of the one before", async () => {
  const answer = later<SearchPage>();
  const openArticle = vi.fn(createSampleApi().openArticle);
  const { user } = await showSearch({
    openArticle, search: async (query) => (query === "new" ? answer.promise : found([card("old")])),
  });
  await searchFor("old");
  // At once, so that the results of before are still there.
  fireEvent.change(field(), { target: { value: "new" } });
  await user.keyboard("{Enter}{Enter}");
  expect(openArticle).not.toHaveBeenCalled();
  expect(field()).toHaveFocus();
  await act(async () => answer.resolve(found([card("new")])));
  expect(selectedRow()).toHaveTextContent("Title new");
  expect(selectedRow()).toHaveFocus();
});

test("Enter without results stays in the field", async () => {
  const { user } = await showSearch({ search: async () => found([]) });
  await user.keyboard("zzzz{Enter}");
  expect(await screen.findByText(/No articles found/)).toBeVisible();
  expect(field()).toHaveFocus();
});

test.each([
  ["en", 1, "1 article found"], ["en", 3, "3 articles found"],
  ["es", 3, "3 artículos encontrados"], ["pt", 3, "3 artigos encontrados"],
])("a screen reader hears in %s that there are %s results", async (language, count, text) => {
  await i18n.changeLanguage(language);
  await showSearch({ search: async () => found(manyCards(count)) });
  await searchFor("a");
  expect(within(screen.getByRole("search")).getByRole("status")).toHaveTextContent(text);
});

test("a screen reader hears that there are more results than were loaded", async () => {
  await showSearch({ search: async () => found(manyCards(100), { next: "next" }) });
  await searchFor("a");
  expect(within(screen.getByRole("search")).getByRole("status")).toHaveTextContent("Many articles found");
});

test("Escape in the field beside an open article closes the article", async () => {
  const { user } = await showSearch({}, "three_panes", createSampleApi(manyArticles(3)));
  await searchFor("article");
  await user.keyboard("{Enter}{Enter}");
  await openReader();
  await user.click(field());
  await user.keyboard("{Escape}");
  expect(opened()).toBeNull();
  expect(field()).toHaveFocus();
  expect(field()).toHaveValue("article");
});
