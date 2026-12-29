import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { UserEvent } from "@testing-library/user-event";
import type { Api, Topics } from "../api";
import { createSampleApi } from "../api/sample";
import { languages } from "../feeds/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import {
  announce, card, feed, goHome, home, later, manyArticles, offered, opened, openMenu, press, ready, rows, selectedRow, setUpBrowser, showMain, title,
} from "./testing";

setUpBrowser();

const priority = () => within(screen.getByRole("region", { name: "Priority" }));
const sample = await createSampleApi().topics();
const withChosen = (...chosen: string[]) => async (): Promise<Topics> => ({ ...sample, chosen });
const pick = (topic: string) => card("a", { reason: { code: "topic", topic }, tags: ["A tag"] });

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test.each(languages)("in %s, the reason names the chosen topic", async (language, all) => {
    await i18n.changeLanguage(language);
    const picks = [pick("space"), card("b", { reason: { code: "important_feed" } })];
    showMain({ home: async () => home({ priority: picks }) }, layout);
    const names = { en: "Space", es: "Espacio", pt: "Espaço" };
    expect(await screen.findByText(names[language])).toBeVisible();
    expect(rows()[1]).toHaveTextContent(all.home.reasons.important_feed);
  });

  test("the open article stays when the set changes", async () => {
    const picks = [card("a"), card("b"), card("c")];
    let shown = home({ priority: picks, rest: [card("d")] });
    const base = createSampleApi();
    const { api, user } = showMain({ home: async () => shown, openArticle: async () => ({ ...(await base.openArticle("en-1", true)), id: "b", title: "Title b" }) }, layout, base);
    await screen.findAllByRole("listitem");
    await user.keyboard("j{Enter}");
    await waitFor(() => expect(opened()).toHaveTextContent("Title b"));
    // It left the set and the whole list, and others came.
    shown = home({ priority: [card("x"), card("y"), card("c")], rest: [card("a"), card("d")] });
    await announce(api);
    expect(opened()).toHaveTextContent("Title b");
    await user.keyboard("j");
    await waitFor(() => expect(selectedRow()).not.toHaveTextContent("Title x"));
  });

  test("the selection does not jump to the top when the set changes", async () => {
    let shown = home({ priority: [card("a"), card("b"), card("c")], rest: [card("d"), card("e")] });
    const { api } = showMain({ home: async () => shown }, layout);
    await screen.findAllByRole("listitem");
    press("j", 2);
    expect(selectedRow()).toHaveTextContent("Title c");
    // It goes back among the others.
    shown = home({ priority: [card("d"), card("x")], rest: [card("a"), card("b"), card("c"), card("e")] });
    await announce(api);
    expect(selectedRow()).toHaveTextContent("Title c");
    expect(selectedRow()).toHaveFocus();
    press("j", 1);
    expect(selectedRow()).toHaveTextContent("Title e");
  });
});

test("a topic that this version does not know gives no reason", async () => {
  showMain({ home: async () => home({ priority: [pick("unheard_of")] }) });
  const row = await screen.findByRole("listitem");
  await screen.findAllByRole("treeitem");
  expect(row).not.toHaveTextContent("unheard_of");
  expect(row).toHaveTextContent("A tag");
});

const articles = (count: number, feed: string) => manyArticles(count).map((one) => ({ ...one, id: `${feed}-${one.id}`, feed }));

describe.each(["one_list", "three_panes"])("in %s, two topics chosen one after the other", (layout) => {
  /** Three picks of an important feed, and enough articles about two topics. */
  async function afternoon() {
    const base = createSampleApi([...articles(3, "lowlevel"), ...articles(12, "desk"), ...articles(12, "oficina")]);
    await base.setFeedTopic("desk", { type: "topic", id: "science" });
    await base.setFeedTopic("oficina", { type: "topic", id: "food" });
    return base;
  }
  const inSettings = () => within(screen.getByRole("region", { name: en.settings.topics.title }));
  const click = async (user: UserEvent, name: string) => user.click(await inSettings().findByRole("checkbox", { name }));
  /** What Home has without anybody seeing it. */
  const picked = async (api: Api) => (await api.home(null, true)).priority.map(({ id }) => id);

  async function choose(changes: Partial<Api> = {}) {
    const shown = showMain(changes, layout, await afternoon());
    await screen.findAllByRole("listitem");
    await shown.user.click(screen.getByRole("button", { name: "Settings" }));
    await click(shown.user, "Science");
    await waitFor(async () => expect((await shown.api.topics()).chosen).toEqual(["science"]));
    // A refresh ends between the two.
    await announce(shown.api);
    expect(await picked(shown.api)).toHaveLength(3);
    await click(shown.user, "Food");
    return shown;
  }
  async function atOnce() {
    const api = await afternoon();
    await api.setTopics(["science", "food"]);
    await api.home(null);
    return picked(api);
  }

  test.each<[string, (user: UserEvent) => Promise<void>]>([
    ["the sidebar", async (user) => user.click(goHome())],
    ["the menu of commands", async (user) => {
      await user.keyboard(openMenu);
      await user.keyboard("home{Enter}");
    }],
    ["another screen", async (user) => {
      await user.click(screen.getByRole("button", { name: "Discover" }));
      await user.click(screen.getByRole("button", { name: "Feeds" }));
      await user.click(goHome());
    }],
    ["another list", async (user) => {
      await user.click(screen.getByRole("button", { name: "Saved" }));
      await user.click(goHome());
    }],
  ])("give the day of both at once when Settings is left by %s", async (_way, leave) => {
    const { api, user } = await choose();
    await waitFor(async () => expect((await api.topics()).chosen).toHaveLength(2));
    await announce(api);
    expect(await picked(api)).toHaveLength(3);
    await leave(user);
    await waitFor(() => expect(priority().getAllByRole("listitem")).toHaveLength(10));
    expect(await picked(api)).toEqual(await atOnce());
    // On Home a change shows at once, as before.
    await act(() => api.setFeedImportant("lowlevel", false));
    expect(title()).toHaveTextContent("Home");
  });

  test("wait for both to be stored when somebody is quicker", async () => {
    const base = await afternoon();
    const answers = [later<void>(), later<void>()];
    const waiting = answers.map(({ promise }) => promise);
    const setTopics: Api["setTopics"] = async (ids) => {
      await waiting.shift();
      await base.setTopics(ids);
    };
    const { api, user } = showMain({ setTopics }, layout, base);
    await screen.findAllByRole("listitem");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await click(user, "Science");
    await click(user, "Food");
    await user.click(goHome());
    await act(async () => answers[0]!.resolve());
    await announce(api);
    expect(priority().getAllByRole("listitem")).toHaveLength(3);
    await act(async () => answers[1]!.resolve());
    await waitFor(() => expect(priority().getAllByRole("listitem")).toHaveLength(10));
    expect(await picked(api)).toEqual(await atOnce());
  });

  test("cost nothing when they are taken back", async () => {
    const { api, user } = await choose();
    await click(user, "Food");
    await click(user, "Science");
    await waitFor(async () => expect((await api.topics()).chosen).toEqual([]));
    await user.click(goHome());
    await announce(api);
    expect(priority().getAllByRole("listitem")).toHaveLength(3);
  });
});

test("behind another screen, Home is asked for as one that nobody sees", async () => {
  const home = vi.fn(createSampleApi().home);
  const { api, user } = showMain({ home });
  await screen.findAllByRole("listitem");
  expect(home).toHaveBeenLastCalledWith(null, false);
  const before = home.mock.calls.length;
  await user.click(screen.getByRole("button", { name: "Settings" }));
  // It is there already.
  expect(home).toHaveBeenCalledTimes(before);
  await announce(api);
  await waitFor(() => expect(home).toHaveBeenLastCalledWith(null, true));
  await user.click(goHome());
  await waitFor(() => expect(home).toHaveBeenLastCalledWith(null, false));
});

test("after a load that failed on the way back, the next way back loads Home again", async () => {
  const base = createSampleApi();
  let fails = false;
  const home = vi.fn<Api["home"]>(async (cursor, isBehind) => (fails && !isBehind ? Promise.reject("storage") : base.home(cursor, isBehind)));
  const { api, user } = showMain({ home }, "one_list", base);
  await screen.findAllByRole("listitem");
  const settings = () => user.click(screen.getByRole("button", { name: "Settings" }));
  await settings();
  await announce(api);
  fails = true;
  await user.click(goHome());
  await waitFor(() => expect(home).toHaveBeenLastCalledWith(null, false));
  // As after any load that fails, what was there stays.
  expect(screen.getAllByRole("listitem").length).toBeGreaterThan(0);
  fails = false;
  await settings();
  const before = home.mock.calls.length;
  await user.click(goHome());
  await waitFor(() => expect(home).toHaveBeenCalledTimes(before + 1));
  expect(home).toHaveBeenLastCalledWith(null, false);
  // It is as it should be now.
  await settings();
  await user.click(goHome());
  expect(home).toHaveBeenCalledTimes(before + 1);
});

test("a choice loads everything that shows it, also without news from Rust", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  const topics = vi.fn(base.topics);
  const feeds = vi.fn(base.feeds);
  const { user } = showMain({ topics, feeds }, "one_list", base);
  await user.click(screen.getByRole("button", { name: "Settings" }));
  const food = await screen.findByRole("checkbox", { name: "Food" });
  const before = [topics, feeds].map((ask) => ask.mock.calls.length);
  await user.click(food);
  await waitFor(() => expect([topics, feeds].map((ask) => ask.mock.calls.length)).toEqual(before.map((count) => count + 1)));
});

describe("topics chosen in the afternoon", () => {
  test("fill the free places at once", async () => {
    // Only the first feed is important.
    const base = createSampleApi([...articles(3, "lowlevel"), ...articles(12, "desk")]);
    await base.setFeedTopic("desk", { type: "topic", id: "space" });
    const { api } = showMain({}, "one_list", base);
    await screen.findAllByRole("listitem");
    expect(priority().getAllByRole("listitem")).toHaveLength(3);
    await act(() => api.setTopics(["science"]));
    await waitFor(() => expect(priority().getAllByRole("listitem")).toHaveLength(10));
    expect(priority().getAllByText("Science")).toHaveLength(7);
  });

  test("leave what is there, and Show more follows them", async () => {
    const { api, user } = showMain();
    const before = (await ready(api)).slice(0, 10).map(({ id }) => id);
    await act(() => api.setTopics(["programming"]));
    expect((await api.home(null)).priority.map(({ id }) => id)).toEqual(before);
    expect(priority().queryByText("Programming")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect((await priority().findAllByText("Programming")).length).toBeGreaterThan(0);
  });
});

describe("an empty Priority", () => {
  const nothing = { home: async () => home({ rest: [card("a")] }), feeds: async () => [feed({ important: false })] };

  test("offers topics beside feeds", async () => {
    const { user } = showMain(nothing);
    await screen.findByRole("region", { name: "Priority" });
    expect(priority().getByRole("button", { name: en.home.choose_feeds })).toBeVisible();
    await user.click(priority().getByRole("button", { name: en.home.choose_topics }));
    expect(title()).toHaveTextContent("Settings");
    expect(screen.getByRole("heading", { name: en.settings.topics.title })).toHaveFocus();
  });

  test.each([true, false])("with chosen topics it says that picks come with new articles, with an important feed: %s", async (important) => {
    showMain({ ...nothing, feeds: async () => [feed({ important })], topics: withChosen("space") });
    const note = await screen.findByText(en.home.no_picks_now);
    expect(note).toHaveTextContent(/New picks come with new articles/);
    // Maybe nothing was picked yet, so nothing is finished either.
    expect(note).not.toHaveTextContent(/left|caught up|done/i);
    expect(screen.queryByRole("button", { name: en.home.choose_topics })).toBeNull();
    expect(screen.queryByRole("button", { name: en.home.choose_feeds })).toBeNull();
  });
});

test("the menu of commands leads to the topics", async () => {
  const { user } = showMain();
  await screen.findAllByRole("listitem");
  expect(await offered(user, en.commands.names.topics)).toEqual([true]);
  await user.keyboard(openMenu);
  await user.keyboard("choose top{Enter}");
  await waitFor(() => expect(screen.getByRole("heading", { name: en.settings.topics.title })).toHaveFocus());
  await user.click(goHome());
  expect(title()).toHaveTextContent("Home");
});

test("without chosen topics Home asks for nothing more and shows the same", async () => {
  const topics = vi.fn(() => Promise.reject("storage"));
  const { api } = showMain({ topics });
  await ready(api);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(priority().getAllByText(en.home.reasons.important_feed)).toHaveLength(10);
});

test.each(languages)("in %s, the reader shows the topics of the feed beside the tags", async (language) => {
  await i18n.changeLanguage(language);
  const base = createSampleApi();
  const { user } = showMain({
    openArticle: async (id, asked) => ({ ...(await base.openArticle(id, asked)), tags: ["<b>SQL</b>"], topics: ["databases", "unheard_of", 3 as unknown as string] }),
  }, "one_list", base);
  await screen.findAllByRole("listitem");
  await user.keyboard("{Enter}");
  const names = { en: "Databases", es: "Bases de datos", pt: "Bancos de dados" };
  const article = within(await screen.findByRole("article"));
  const topic = await article.findByText(names[language]);
  const list = topic.closest("ul")!;
  expect([...list.children].map((one) => one.textContent)).toEqual([`${i18n.t("reader.topic")} ${names[language]}`, "<b>SQL</b>"]);
  // The article can be in another language than the app.
  expect(topic.closest("[lang]")).toHaveAttribute("lang", language);
});

test("a tag that says the same as a topic is shown once", async () => {
  const base = createSampleApi();
  const { user } = showMain({
    openArticle: async (id, asked) => ({ ...(await base.openArticle(id, asked)), tags: [" databases ", "SQL", "Databases of mine"], topics: ["databases"] }),
  }, "one_list", base);
  await screen.findAllByRole("listitem");
  await user.keyboard("{Enter}");
  const topic = await within(await screen.findByRole("article")).findByText("Databases");
  expect([...topic.closest("ul")!.children].map((one) => one.textContent)).toEqual(["Topic: Databases", "SQL", "Databases of mine"]);
});
