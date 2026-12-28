import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api, FeedInfo, ListId, ListPage } from "../api";
import { createSampleApi } from "../api/sample";
import i18n from "../i18n";
import en from "../locales/en.json";
import type { Sidebar } from "./Sidebar";
import {
  announce, card, feed, goHome, goSaved, home, later, manyArticles, manyCards, opened, openMenu, openReader, pass, press, ready, rows, selectedRow, setUpBrowser, showMain, title, treeRows,
} from "./testing";
import { useUnread } from "./useUnread";

const lists: [string, ListId][] = [
  ["Programming", { type: "folder", id: "code" }],
  ["Databases", { type: "folder", id: "databases" }],
  ["Query Plan", { type: "feed", id: "query" }],
  ["Desk Software", { type: "feed", id: "desk" }],
];
vi.mock("./Sidebar", async (original) => {
  const real = await original<{ Sidebar: typeof Sidebar }>();
  return {
    Sidebar: (props: Parameters<typeof Sidebar>[0]) => (
      <>
        <real.Sidebar {...props} />
        <pre data-counts>{JSON.stringify(useUnread())}</pre>
      </>
    ),
  };
});

setUpBrowser();

const openList = async (name: string) => fireEvent.click((await treeRows(name))[0]!);
async function runCommand(user: ReturnType<typeof showMain>["user"], name: string) {
  await user.keyboard(openMenu);
  await user.keyboard(name);
  await user.keyboard("{Enter}");
}

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test("the list of a folder has its name and its articles, and the keys work", async () => {
    const base = createSampleApi();
    const { api, user } = showMain({}, layout, base);
    await ready(api);
    await openList("Databases");
    await waitFor(() => expect(title()).toHaveTextContent("Databases"));
    expect(await screen.findByRole("heading", { level: 2, name: "Databases" })).toBeVisible();
    const { items } = await base.articlesIn(lists[1]![1], null);
    await waitFor(() => expect(rows()).toHaveLength(items.length));
    expect(selectedRow()).toHaveTextContent(items[0]!.title);
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("jjk");
    expect(selectedRow()).toHaveTextContent(items[1]!.title);
    await user.keyboard("s");
    expect((await base.saved(null)).items.map(({ id }) => id)).toEqual([items[1]!.id]);
    await user.keyboard("e");
    expect(rows()).toHaveLength(items.length - 1);
    expect(selectedRow()).toHaveTextContent(items[2]!.title);
    await user.keyboard("z");
    await waitFor(() => expect(rows()).toHaveLength(items.length));
  });

  test("Escape goes from the article to the list, to Home, and then nowhere", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await openList("Query Plan");
    await screen.findByRole("heading", { level: 2, name: "Query Plan" });
    await user.keyboard("{Enter}");
    await openReader();
    await user.keyboard("{Escape}");
    expect(opened()).toBeNull();
    expect(title()).toHaveTextContent("Query Plan");
    await user.keyboard("{Escape}");
    expect(title()).toHaveTextContent("Home");
    await waitFor(() => expect(selectedRow()).toHaveTextContent(cards[0]!.title));
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(title()).toHaveTextContent("Home");
  });

  test("a list that was removed meanwhile gives way to Home", async () => {
    const { api } = showMain({}, layout);
    await ready(api);
    await openList("Query Plan");
    await screen.findByRole("heading", { level: 2, name: "Query Plan" });
    await act(() => api.removeFeed("query"));
    await waitFor(() => expect(title()).toHaveTextContent("Home"));
    expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(5);
    // It opens again once it is back.
    await act(() => api.restoreFeed("query"));
    await openList("Query Plan");
    expect(await screen.findByRole("heading", { level: 2, name: "Query Plan" })).toBeVisible();
  });

  test("an article stays open when its list is removed, and closing it leads to Home", async () => {
    const { api, user } = showMain({}, layout);
    await ready(api);
    await openList("Query Plan");
    await screen.findByRole("heading", { level: 2, name: "Query Plan" });
    await user.keyboard("{Enter}");
    await openReader();
    await act(() => api.removeFeed("query"));
    expect(opened()).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(title()).toHaveTextContent("Home"));
  });

  test("Mark all as done says how many, and Undo brings them back", async () => {
    const base = createSampleApi();
    const { api, user } = showMain({}, layout, base);
    await ready(api);
    await openList("Databases");
    await screen.findByRole("heading", { level: 2, name: "Databases" });
    const count = rows().length;
    await runCommand(user, "Mark all as done");
    expect(await screen.findByText(`${count} articles marked as done`)).toBeVisible();
    await waitFor(() => expect(rows()).toHaveLength(0));
    expect((await base.articlesIn(lists[1]![1], null)).items).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(rows()).toHaveLength(count));
    await runCommand(user, "Mark all as done");
    await waitFor(() => expect(rows()).toHaveLength(0));
    await user.keyboard("z");
    await waitFor(() => expect(rows()).toHaveLength(count));
  });

  test("an article that merged into another one stays open, and E and S still work", async () => {
    let rest = ["a", "b", "c"].map((id) => card(id));
    const sample = createSampleApi();
    const setDone = vi.fn(async () => {});
    const setSaved = vi.fn(async () => {});
    const { api, user } = showMain({
      home: async () => home({ rest }), setDone, setSaved,
      openArticle: async (id) => ({ ...(await sample.openArticle("en-1", true)), id, title: `Title ${id}` }),
    }, layout);
    await screen.findAllByRole("listitem");
    await user.keyboard("j{Enter}");
    await screen.findByRole("heading", { name: "Title b" });
    // The lead has another ID.
    rest = [card("a"), card("lead"), card("c")];
    await announce(api);
    expect(screen.getByRole("heading", { name: "Title b" })).toBeInTheDocument();
    await user.keyboard("s");
    expect(setSaved).toHaveBeenCalledExactlyOnceWith("b", true);
    expect(within(await openReader()).getByRole("button", { name: "Saved" })).toBeVisible();
    await user.keyboard("e");
    expect(setDone).toHaveBeenCalledExactlyOnceWith("b", true);
    expect(opened()).toBeNull();
    expect(selectedRow()).toHaveTextContent("Title lead");
  });
});

test("a list that was left while reading, and came back, opens at the first click", async () => {
  const base = createSampleApi();
  let isThere = true;
  const articlesIn = vi.fn<Api["articlesIn"]>(async (list, cursor) => {
    if (!isThere) throw "not_found";
    return base.articlesIn(list, cursor);
  });
  const { api, user } = showMain({ articlesIn }, "one_list", base);
  await ready(api);
  await openList("Query Plan");
  await screen.findByRole("heading", { level: 2, name: "Query Plan" });
  await user.keyboard("{Enter}");
  await openReader();
  isThere = false;
  await announce(api);
  await user.click(goHome());
  isThere = true;
  await openList("Query Plan");
  await act(async () => {});
  expect(title()).toHaveTextContent("Query Plan");
});

test("Mark all as done runs once at a time", async () => {
  const answer = later<Awaited<ReturnType<Api["doneAll"]>>>();
  const doneAll = vi.fn(() => answer.promise);
  const { api, user } = showMain({ doneAll });
  await ready(api);
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  await runCommand(user, "mark all");
  await runCommand(user, "mark all");
  expect(doneAll).toHaveBeenCalledOnce();
  await act(async () => answer.reject("storage"));
});

test("Mark all as done tells which list was on the screen", async () => {
  let loads = 0;
  const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "x", count: 1 }));
  const { api, user } = showMain({
    doneAll,
    articlesIn: async (_, cursor) =>
      cursor === null
        ? { items: [card("a")], next: "more", moment: `load ${++loads}` }
        : { items: [card("b")], next: null, moment: null },
  });
  await ready(api);
  await openList("Databases");
  await screen.findByText("Title a");
  await screen.findByText("Title b");
  const shown = `load ${loads}`;
  await runCommand(user, "mark all");
  await waitFor(() => expect(doneAll).toHaveBeenCalledOnce());
  expect(doneAll.mock.calls[0]![1]).toBe(shown);

  // A list that is not on the screen has none, not even the one from before.
  await user.click(goHome());
  await user.click(await screen.findByRole("button", { name: "Options for Databases" }));
  await user.click(await screen.findByRole("menuitem", { name: "Mark all as done" }));
  await waitFor(() => expect(doneAll).toHaveBeenCalledTimes(2));
  expect(doneAll.mock.calls[1]![1]).toBeNull();
});

test("after a list failed to load again, Mark all as done shows it first and marks nothing", async () => {
  let answer: () => Promise<ListPage> = async () => ({ items: [card("a")], next: null, moment: "old" });
  const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "x", count: 2 }));
  const { api, user } = showMain({ doneAll, articlesIn: () => answer() });
  await ready(api);
  await openList("Databases");
  await screen.findByText("Title a");
  answer = () => Promise.reject("storage");
  await announce(api);
  // What is on the screen may not be what the list has by now.
  expect(screen.getByText("Title a")).toBeVisible();
  await runCommand(user, "mark all");
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();

  const slow = later<ListPage>();
  answer = () => slow.promise;
  await runCommand(user, "mark all");
  const both: ListPage = { items: [card("a"), card("b")], next: null, moment: "new" };
  answer = async () => both;
  await act(async () => slow.resolve(both));
  expect(await screen.findByText("Title b")).toBeVisible();
  expect(await screen.findByText(en.home.all_done_look)).toBeVisible();
  expect(doneAll).not.toHaveBeenCalled();

  await runCommand(user, "mark all");
  await waitFor(() => expect(doneAll).toHaveBeenCalledExactlyOnceWith({ type: "folder", id: "databases" }, "new"));
});

test("after a list failed the first time, Mark all as done shows it first and marks nothing", async () => {
  let answer: () => Promise<ListPage> = () => Promise.reject("storage");
  const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "x", count: 1 }));
  const { api, user } = showMain({ doneAll, articlesIn: () => answer() });
  await ready(api);
  await openList("Databases");
  await screen.findByRole("alert");
  answer = async () => ({ items: [card("a")], next: null, moment: "new" });
  await user.click(await screen.findByRole("button", { name: "Options for Databases" }));
  await user.click(await screen.findByRole("menuitem", { name: "Mark all as done" }));
  expect(await screen.findByText(en.home.all_done_look)).toBeVisible();
  expect(screen.getByText("Title a")).toBeVisible();
  expect(doneAll).not.toHaveBeenCalled();
});

test("while a list loads for the first time, Mark all as done waits for it", async () => {
  const [slow, newer] = [later<ListPage>(), later<ListPage>()];
  let answer = slow;
  const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "x", count: 1 }));
  const { api, user } = showMain({ doneAll, articlesIn: () => answer.promise });
  await ready(api);
  await openList("Databases");
  await user.click(await screen.findByRole("button", { name: "Options for Databases" }));
  await user.click(await screen.findByRole("menuitem", { name: "Mark all as done" }));
  // News makes the list load once more, and only that one counts.
  answer = newer;
  await announce(api);
  await act(async () => slow.resolve({ items: [card("a")], next: null, moment: "old" }));
  expect(doneAll).not.toHaveBeenCalled();
  await act(async () => newer.resolve({ items: [card("a")], next: null, moment: "new" }));
  await waitFor(() => expect(doneAll).toHaveBeenCalledOnce());
  expect(doneAll.mock.calls[0]![1]).toBe("new");
});

test("Mark all as done is only possible in a list with articles, and has no key", async () => {
  const { api, user } = showMain({ articlesIn: async (list) => ({ items: list.id === "code" ? [card("a")] : [], next: null, moment: null }) });
  await ready(api);
  const isOffered = async () => {
    await user.keyboard(openMenu);
    const option = await screen.findByRole("option", { name: "Mark all as done" });
    const offered = option.getAttribute("aria-disabled") !== "true";
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    return offered;
  };
  expect(await isOffered()).toBe(false);
  await openList("Programming");
  await screen.findByText("Title a");
  expect(await isOffered()).toBe(true);
  await openList("Databases");
  await waitFor(() => expect(rows()).toHaveLength(0));
  expect(await isOffered()).toBe(false);
});

test.each([
  ["en", "1 article marked as done"],
  ["es", "1 artículo marcado como hecho"],
  ["pt", "1 artigo marcado como concluído"],
])("one article is counted as one in %s", async (language, text) => {
  await i18n.changeLanguage(language);
  const { api, user } = showMain({ doneAll: async () => ({ at: "x", count: 1 }) });
  await ready(api);
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  await runCommand(user, i18n.t("commands.names.done_all"));
  expect(await screen.findByText(text)).toBeVisible();
});

test("marking all that fails says so, and so does its undo", async () => {
  const base = createSampleApi();
  let isDown = true;
  const { api, user } = showMain({
    doneAll: (...args) => (isDown ? Promise.reject("storage") : base.doneAll(...args)),
    undoDoneAll: () => Promise.reject("storage"),
  }, "one_list", base);
  await ready(api);
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  const count = rows().length;
  await runCommand(user, "Mark all as done");
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  expect(rows()).toHaveLength(count);
  isDown = false;
  await runCommand(user, "Mark all as done");
  await waitFor(() => expect(rows()).toHaveLength(0));
  await user.keyboard("z");
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
});

test("a list never shows the articles of the one before", async () => {
  const slow = { databases: later<ListPage>(), query: later<ListPage>() };
  const { api } = showMain({
    articlesIn: async (list) =>
      list.id === "code" ? { items: [card("code")], next: null, moment: null } : slow[list.id as "query"].promise,
  });
  await ready(api);
  await openList("Programming");
  await screen.findByText("Title code");
  await openList("Databases");
  expect(screen.queryByText("Title code")).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("Loading your articles");
  await openList("Query Plan");
  await act(async () => slow.databases.resolve({ items: [card("databases")], next: null, moment: null }));
  expect(rows()).toHaveLength(0);
  await act(async () => slow.query.resolve({ items: [card("query")], next: null, moment: null }));
  expect(screen.getByText("Title query")).toBeVisible();
  expect(rows()).toHaveLength(1);
});

test("a page of the list before is not added to the next one", async () => {
  const slow = later<ListPage>();
  const { api } = showMain({
    articlesIn: async (list, cursor) =>
      cursor ? slow.promise : { items: manyCards(3, `${list.id} `), next: list.id === "code" ? "more" : null, moment: null },
  });
  await ready(api);
  await openList("Programming");
  await screen.findByText("Title code 0");
  await openList("Databases");
  await screen.findByText("Title databases 0");
  await act(async () => slow.resolve({ items: [card("late")], next: null, moment: null }));
  expect(rows()).toHaveLength(3);
  expect(screen.queryByText("Title late")).toBeNull();
});

test("the last list keeps its place, and another one starts at the top", async () => {
  const { api, user } = showMain({}, "one_list", createSampleApi());
  await ready(api);
  await openList("Programming");
  await screen.findByRole("heading", { level: 2, name: "Programming" });
  await user.keyboard("jjj");
  const kept = selectedRow()!.textContent;
  await user.click(goHome());
  await openList("Programming");
  await waitFor(() => expect(selectedRow()?.textContent).toBe(kept));
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  expect(selectedRow()).toBe(within(screen.getByRole("main")).getAllByRole("listitem")[0]!.querySelector("button"));
});

test.each([
  ["en", "Nothing left to read here. New articles appear as soon as there are any."],
  ["es", "No queda nada por leer aquí. Los artículos nuevos aparecen en cuanto los haya."],
  ["pt", "Não há mais nada para ler aqui. Os artigos novos aparecem assim que houver."],
])("an empty list says so in %s, under its name", async (language, text) => {
  await i18n.changeLanguage(language);
  showMain({ articlesIn: async () => ({ items: [], next: null, moment: null }) });
  await screen.findAllByRole("listitem");
  await openList("Databases");
  expect(await screen.findByText(text)).toBeVisible();
  expect(within(screen.getByRole("main")).getAllByText("Databases").length).toBeGreaterThan(1);
});

test("an empty list of a feed that fails says why", async () => {
  const { user } = showMain({
    articlesIn: async () => ({ items: [], next: null, moment: null }),
    feeds: async () => [feed({ id: "desk", lastError: "server" }), feed({ title: "Other" })],
  });
  await screen.findAllByRole("listitem");
  await openList("A feed");
  expect(await screen.findByText(/The site has a problem of its own/)).toBeVisible();
  expect(screen.queryByText(/Nothing left/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "See your feeds" }));
  expect(title()).toHaveTextContent("Feeds");
});

describe("an empty folder", () => {
  const show = async (errors: Record<string, FeedInfo["lastError"]>, language = "en") => {
    await i18n.changeLanguage(language);
    const base = createSampleApi();
    const feeds = async () => (await base.feeds()).map((feed) => ({ ...feed, lastError: errors[feed.id] ?? null }));
    const shown = showMain({ articlesIn: async () => ({ items: [], next: null, moment: null }), feeds }, "one_list", base);
    await screen.findAllByRole("listitem");
    await waitFor(() => expect(counts()).not.toBeNull());
    await openList("Databases");
    return shown;
  };

  test.each([
    ["en", "None of the feeds in this folder could be loaded."],
    ["es", "No se pudo cargar ninguna de las fuentes de esta carpeta."],
    ["pt", "Não foi possível carregar nenhuma das fontes desta pasta."],
  ])("whose feeds all fail says so in %s, and leads to them", async (language, text) => {
    const { user } = await show({ query: "server" }, language);
    expect(await screen.findByText(new RegExp(text))).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("home.see_feeds") }));
    expect(title()).toHaveTextContent(i18n.t("home.views.feeds"));
  });

  test("whose feeds cannot be reached says that there is no connection", async () => {
    await show({ query: "network" });
    expect(await screen.findByText("No connection")).toBeVisible();
  });

  test("with a feed that works has nothing left to read, whatever other folders do", async () => {
    await show({ desk: "server", lowlevel: "server" });
    expect(await screen.findByText(/Nothing left to read/)).toBeVisible();
  });
});

test("a list that fails can be tried again", async () => {
  const base = createSampleApi();
  const articlesIn = vi.fn(base.articlesIn).mockRejectedValueOnce("storage");
  const { api, user } = showMain({ articlesIn }, "one_list", base);
  await ready(api);
  await openList("Databases");
  expect(await screen.findByRole("alert")).toHaveTextContent("Your articles could not be loaded");
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(2);
});

test("a long or hostile name of a list is ordinary text on one line", async () => {
  const name = "<img src=x onerror=alert(1)>".repeat(20);
  showMain({ folders: async () => [{ type: "folder", id: "code", name, children: [] }] });
  await screen.findAllByRole("listitem");
  await openList("<img");
  const heading = await screen.findByRole("heading", { level: 2, name });
  expect(heading).toHaveClass("truncate");
  expect(heading).toHaveAttribute("dir", "auto");
  expect(document.querySelector("img")).toBeNull();
});

// The counts. The tree has the folder "Programming" with Query Plan, and "Databases" with it too.

const counts = () => JSON.parse(document.querySelector("[data-counts]")!.textContent!) as Awaited<ReturnType<Api["unread"]>>;
/** Gives an article to every ID. */
const sample = createSampleApi();
const openArticle: Api["openArticle"] = async (id) => ({ ...(await sample.openArticle("en-1", true)), id });

test("reading and marking lower the counts at once, by the feeds of the article", async () => {
  const unread = async () => ({ feeds: { query: 5, desk: 4, lowlevel: 1 }, folders: { code: 6, spanish: 0, databases: 5 }, unchecked: 0 });
  const { user } = showMain({
    unread, openArticle, setDone: async () => {},
    home: async () => home({ rest: [
      card("a", { feeds: ["query", "desk"] }), card("b", { feeds: ["query"], read: true }), card("c", { feeds: ["desk", "gone"] }),
    ] }),
  });
  await screen.findAllByRole("listitem");
  await waitFor(() => expect(counts()).not.toBeNull());
  await user.keyboard("{Enter}");
  await openReader();
  const afterReading = { feeds: { query: 4, desk: 3, lowlevel: 1 }, folders: { code: 5, spanish: 0, databases: 4 }, unchecked: 0 };
  expect(counts()).toEqual(afterReading);
  // It was read already, and so was the next one.
  await user.keyboard("ee");
  expect(counts()).toEqual(afterReading);
  await user.keyboard("e");
  expect(counts().feeds).toEqual({ query: 4, desk: 2, lowlevel: 1 });
  await user.keyboard("z");
  expect(counts()).toEqual(afterReading);
});

test("reading what was done before lowers no count", async () => {
  const { user } = showMain({
    unread: async () => ({ feeds: { f: 3 }, folders: {}, unchecked: 0 }), openArticle,
    saved: async () => ({ items: [card("a", { done: true, saved: true })], next: null }),
  });
  await user.click(goSaved());
  await screen.findByText("Title a");
  await waitFor(() => expect(counts()).not.toBeNull());
  await user.keyboard("{Enter}");
  await openReader();
  expect(counts().feeds).toEqual({ f: 3 });
});

test("a change that is not stored brings the count back, and no count is below 0", async () => {
  const answer = later<void>();
  const { user } = showMain({
    unread: async () => ({ feeds: { f: 0, query: 2 }, folders: {}, unchecked: 0 }),
    setDone: () => answer.promise,
    home: async () => home({ rest: [card("a", { feeds: ["f", "query"] })] }),
  });
  await screen.findAllByRole("listitem");
  await waitFor(() => expect(counts()).not.toBeNull());
  await user.keyboard("e");
  expect(counts().feeds).toEqual({ f: 0, query: 1 });
  await act(async () => answer.reject("storage"));
  expect(counts().feeds).toEqual({ f: 0, query: 2 });
});

test("saving an article does not ask for the counts again", async () => {
  vi.useFakeTimers();
  const unread = vi.fn<Api["unread"]>(async () => ({ feeds: { f: 1 }, folders: {}, unchecked: 0 }));
  showMain({ unread, setSaved: async () => {}, home: async () => home({ rest: [card("a")] }) });
  await pass(10_000);
  press("s", 1);
  await pass(10_000);
  expect(unread).toHaveBeenCalledOnce();
});

test("the store is asked for the counts at most every 5 seconds", async () => {
  vi.useFakeTimers();
  const base = createSampleApi();
  let count = 0;
  const unread = vi.fn(async () => ({ feeds: { query: ++count }, folders: {}, unchecked: 0 }));
  const { api } = showMain({ unread }, "one_list", base);
  await pass(10);
  expect(unread).toHaveBeenCalledOnce();
  for (let i = 0; i < 10; i++) {
    await announce(api);
    await pass(450);
  }
  expect(unread).toHaveBeenCalledOnce();
  await pass(600);
  expect(unread).toHaveBeenCalledTimes(2);
  expect(counts().feeds.query).toBe(2);
  // Nothing changed since then.
  await pass(60_000);
  expect(unread).toHaveBeenCalledTimes(2);
  await announce(api);
  await pass(0);
  expect(unread).toHaveBeenCalledTimes(3);
});

test("while feeds were never checked, the counts follow the list", async () => {
  vi.useFakeTimers();
  const base = createSampleApi();
  let unchecked = 0;
  const unread = vi.fn(async () => ({ feeds: { query: 1 }, folders: {}, unchecked }));
  const { api } = showMain({ unread }, "one_list", base);
  await pass(10);
  unchecked = 8;
  // As after new feeds were added: the change is asked about at once.
  await act(() => base.setFeedImportant("query", false));
  await pass(5_000);
  const before = unread.mock.calls.length;
  for (let left = 7; left >= 0; left--) {
    unchecked = left;
    await announce(api);
    await pass(1_000);
    expect(counts().unchecked).toBe(left);
  }
  expect(unread.mock.calls.length - before).toBeLessThanOrEqual(9);
  // From then on it has time again.
  const after = unread.mock.calls.length;
  for (let i = 0; i < 4; i++) {
    await announce(api);
    await pass(1_000);
  }
  expect(unread.mock.calls.length - after).toBeLessThanOrEqual(1);
});

test("the store has the last word a little after the last change, and a failure keeps the counts", async () => {
  vi.useFakeTimers();
  const unread = vi.fn<Api["unread"]>(async () => ({ feeds: { query: 9 }, folders: {}, unchecked: 0 }));
  showMain({ unread, setDone: async () => {}, home: async () => home({ rest: [card("a", { feeds: ["query"] }), card("b", { feeds: ["query"] })] }) });
  await pass(20_000);
  expect(unread).toHaveBeenCalledOnce();
  press("e", 1);
  await pass(0);
  expect(counts().feeds.query).toBe(8);
  // Not at once: what was just marked may not be stored yet.
  expect(unread).toHaveBeenCalledOnce();
  await pass(4_000);
  press("e", 1);
  await pass(1_000);
  expect(unread).toHaveBeenCalledTimes(2);
  // Counted before the second one was stored, for all we know.
  unread.mockRejectedValueOnce("storage");
  await pass(5_000);
  expect(unread).toHaveBeenCalledTimes(3);
  expect(counts().feeds.query).toBe(9);
  await pass(60_000);
  expect(unread).toHaveBeenCalledTimes(3);
});

test("the counts of the Feeds screen are the same ones", async () => {
  const unread = vi.fn(async () => ({ feeds: { f: 3 }, folders: {}, unchecked: 0 }));
  const { user } = showMain({ unread, openArticle, feeds: async () => [feed()], home: async () => home({ rest: manyArticles(1).map(({ id }) => card(id)) }) });
  await screen.findAllByRole("listitem");
  await user.keyboard("{Enter}");
  await openReader();
  await user.click(screen.getByRole("button", { name: "Feeds" }));
  expect(await within(screen.getByRole("main")).findByText("2 unread")).toBeVisible();
  expect(unread).toHaveBeenCalledOnce();
  await user.click(goSaved());
});

test("a folder counts an article of two of its feeds once", async () => {
  const { user } = showMain({
    setDone: async () => {}, folders: async () => [
      { type: "folder", id: "both", name: "Both", children: [
        { type: "feed", id: "1", feedId: "a" },
        { type: "folder", id: "inner", name: "Inner", children: [{ type: "feed", id: "2", feedId: "b" }] },
      ] },
    ],
    unread: async () => ({ feeds: { a: 3, b: 3 }, folders: { both: 5, inner: 3 }, unchecked: 0 }),
    home: async () => home({ rest: [card("x", { feeds: ["a", "b"] })] }),
  });
  await screen.findAllByRole("listitem");
  await waitFor(() => expect(counts()).not.toBeNull());
  await user.keyboard("e");
  expect(counts()).toMatchObject({ feeds: { a: 2, b: 2 }, folders: { both: 4, inner: 2 } });
});

test("Mark all as done closes the open article", async () => {
  const { user } = showMain({}, "three_panes");
  await screen.findAllByRole("listitem");
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  await user.keyboard("{Enter}");
  await openReader();
  await runCommand(user, "mark all");
  await waitFor(() => expect(opened()).toBeNull());
});

describe("when the store announces nothing by itself", () => {
  test("Mark all as done and its undo show in the list and in the counts", async () => {
    const base = createSampleApi(undefined, { isSilent: true });
    const { user } = showMain({}, "one_list", base);
    await screen.findAllByRole("listitem");
    await openList("Databases");
    await screen.findByRole("heading", { level: 2, name: "Databases" });
    const before = rows().length;
    const unread = counts().folders.databases!;
    expect(unread).toBeGreaterThan(0);
    await runCommand(user, "mark all");
    await waitFor(() => expect(rows()).toHaveLength(0));
    await waitFor(() => expect(counts().folders.databases).toBe(0), { timeout: 2000 });
    await user.keyboard("z");
    await waitFor(() => expect(rows()).toHaveLength(before));
    await waitFor(() => expect(counts().folders.databases).toBe(unread), { timeout: 2000 });
  });
});

test("articles that were marked do not stay when the list cannot be loaded again", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  const articlesIn = vi.fn(base.articlesIn);
  const { user } = showMain({ articlesIn }, "one_list", base);
  await screen.findAllByRole("listitem");
  await openList("Databases");
  await screen.findByRole("heading", { level: 2, name: "Databases" });
  articlesIn.mockRejectedValueOnce("storage");
  await runCommand(user, "mark all");
  expect(await screen.findByRole("alert")).toHaveTextContent("Your articles could not be loaded");
  expect(rows()).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText(/Nothing left to read/)).toBeVisible();
});

test("an open list has the new name after its folder or feed was renamed", async () => {
  const { api } = showMain();
  await screen.findAllByRole("listitem");
  await openList("Databases");
  await waitFor(() => expect(title()).toHaveTextContent("Databases"));
  await act(() => api.renameFolder("databases", "Storage"));
  await waitFor(() => expect(title()).toHaveTextContent("Storage"));
  await openList("Query Plan");
  await waitFor(() => expect(title()).toHaveTextContent("Query Plan"));
  await act(() => api.renameFeed("query", "Plans"));
  await waitFor(() => expect(title()).toHaveTextContent("Plans"));
});
