import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Topics } from "../api";
import { createSampleApi } from "../api/sample";
import { languages } from "../feeds/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import {
  announce, card, feed, goHome, home, manyArticles, offered, opened, openMenu, press, ready, rows, selectedRow, setUpBrowser, showMain, title,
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

describe("topics chosen in the afternoon", () => {
  test("fill the free places at once", async () => {
    const articles = (count: number, feed: string) => manyArticles(count).map((one) => ({ ...one, id: `${feed}-${one.id}`, feed }));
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
    expect(await screen.findByText(en.home.no_picks_now)).toHaveTextContent(/New picks come with new articles/);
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
