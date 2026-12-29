import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api, CatalogueTopic, Topics } from "../api";
import { createSampleApi } from "../api/sample";
import { feedRow, languages } from "../feeds/testing";
import { nameOf } from "../folders/testing";
import { announce, feed, goHome, later, setUpBrowser, showMain, tabTo, title, withoutFeeds } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";

setUpBrowser();

const texts = en.settings.topics;

async function showTopics(changes: Partial<Api> = {}, base?: Api) {
  const shown = showMain(changes, "one_list", base);
  await shown.user.click(screen.getByRole("button", { name: i18n.t("home.views.settings") }));
  await section().findAllByRole("checkbox");
  return shown;
}
const section = () => within(screen.getByRole("region", { name: i18n.t("settings.topics.title") }));
const box = (name: string) => section().getByRole("checkbox", { name });
const below = (topic: string) => section().getByRole("button", { name: `Topics in ${topic}` });
const suggestions = () => within(section().getByRole("group", { name: texts.suggested }));

test("the first level is there with the number of feeds, and nothing is chosen", async () => {
  await showTopics();
  expect(section().getAllByRole("checkbox").map((one) => one.getAttribute("aria-labelledby") && document.getElementById(one.getAttribute("aria-labelledby")!)!.textContent))
    .toEqual(["Programming", "Science", "News", "Food"]);
  expect(section().queryAllByRole("checkbox", { checked: true })).toHaveLength(0);
  // Query Plan is about databases, which is below.
  expect(box("Programming")).toHaveAccessibleDescription("3 feeds");
  expect(box("Food")).toHaveAccessibleDescription("2 feeds");
  expect(box("News")).toHaveAccessibleDescription(texts.none);
});

test("a topic is chosen and removed with only the keyboard", async () => {
  const { api, user } = await showTopics();
  await tabTo(user, () => below("Programming"));
  await user.keyboard("{Enter}");
  expect(below("Programming")).toHaveAttribute("aria-expanded", "true");
  await user.tab();
  expect(box("Databases")).toHaveFocus();
  await user.keyboard(" ");
  await waitFor(async () => expect((await api.topics()).chosen).toEqual(["databases"]));
  expect(box("Databases")).toBeChecked();
  expect(box("Databases")).toHaveFocus();
  expect(box("Programming")).not.toBeChecked();
  expect(box("Programming")).toHaveAccessibleDescription("1 chosen · 3 feeds");
  // Whether there are feeds is said beside the chosen one.
  await user.click(below("Science"));
  await user.click(box("Space"));
  expect(box("Science")).toHaveAccessibleDescription("1 chosen");
  await user.click(box("Space"));
  box("Databases").focus();
  await user.keyboard(" ");
  await waitFor(async () => expect((await api.topics()).chosen).toEqual([]));
  // The list does not close under the focus.
  expect(box("Databases")).toHaveFocus();
});

test("a topic of the first level includes all below it", async () => {
  const { api, user } = await showTopics();
  await user.click(below("Programming"));
  await user.click(box("Databases"));
  await user.click(box("Programming"));
  expect(box("Programming")).toHaveAccessibleDescription("all of it · 3 feeds");
  expect(box("Databases")).toBeChecked();
  expect(box("Databases")).toBeDisabled();
  await waitFor(async () => expect((await api.topics()).chosen).toEqual(["programming"]));
  await user.click(box("Programming"));
  expect(box("Databases")).toBeEnabled();
  expect(box("Databases")).not.toBeChecked();
});

test("what is chosen below shows from the start", async () => {
  const base = createSampleApi();
  await base.setTopics(["space"]);
  await showTopics({}, base);
  expect(box("Space")).toBeChecked();
  expect(below("Science")).toHaveAttribute("aria-expanded", "true");
  expect(below("Programming")).toHaveAttribute("aria-expanded", "false");
  expect(section().queryByRole("checkbox", { name: "Databases" })).toBeNull();
});

test("a chosen topic without feeds leads to them in Discover", async () => {
  const { user } = await showTopics();
  expect(section().queryByRole("button", { name: /^Find feeds/ })).toBeNull();
  await user.click(below("Science"));
  await user.click(box("Space"));
  expect(box("Space")).toHaveAccessibleDescription(texts.none);
  await user.click(section().getByRole("button", { name: "Find feeds on Space" }));
  expect(title()).toHaveTextContent("Discover");
  expect(await screen.findByText("Orbit Report")).toBeVisible();
  expect(screen.getByRole("button", { name: /^Space/ })).toHaveAttribute("aria-current", "true");
  expect(screen.getByRole("button", { name: "Discover" })).toHaveFocus();
});

test("topics of the feeds are suggested, and chosen and removed with one key", async () => {
  const { api, user } = await showTopics();
  const names = () => suggestions().getAllByRole("button").map((button) => button.textContent);
  const suggestion = (name: string) => suggestions().getByRole("button", { name });
  expect(names()).toEqual(["Programming", "Food"]);
  suggestion("Programming").focus();
  await user.keyboard("{Enter}");
  expect(box("Programming")).toBeChecked();
  await waitFor(async () => expect((await api.topics()).chosen).toEqual(["programming"]));
  // Nothing goes away, so nothing moves under the pointer, and the focus stays.
  expect(names()).toEqual(["Programming", "Food"]);
  expect(suggestion("Programming")).toHaveAttribute("aria-pressed", "true");
  expect(suggestion("Programming")).toHaveFocus();
  await user.click(box("Food"));
  expect(suggestion("Food")).toHaveAttribute("aria-pressed", "true");
  await user.click(suggestion("Programming"));
  expect(box("Programming")).not.toBeChecked();
  expect(suggestion("Programming")).toHaveAttribute("aria-pressed", "false");
  await waitFor(async () => expect((await api.topics()).chosen).toEqual(["food"]));
  expect(names()).toEqual(["Programming", "Food"]);
  // The next visit suggests only what is not chosen.
  await user.click(goHome());
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(names()).toEqual(["Programming"]);
});

test("a suggestion that a chosen first level includes cannot be removed alone", async () => {
  const base = createSampleApi();
  for (const id of ["desk", "faro"]) await base.setFeedTopic(id, { type: "topic", id: "space" });
  const { api, user } = await showTopics({}, base);
  const space = () => suggestions().getByRole("button", { name: "Space" });
  await user.click(box("Science"));
  expect(space()).toHaveAttribute("aria-pressed", "true");
  expect(space()).toHaveAttribute("aria-disabled", "true");
  await user.click(space());
  await waitFor(async () => expect((await api.topics()).chosen).toEqual(["science"]));
});

test("a suggestion from the second level shows where it is", async () => {
  const base = createSampleApi();
  await base.setFeedTopic("desk", { type: "topic", id: "space" });
  await base.setFeedTopic("faro", { type: "topic", id: "space" });
  const { user } = await showTopics({}, base);
  await user.click(suggestions().getByRole("button", { name: "Space" }));
  expect(box("Space")).toBeChecked();
});

describe("the feeds without a topic", () => {
  test("are counted, and Feeds shows only them", async () => {
    const { user } = await showTopics();
    expect(section().getByText("4 of your 11 feeds have a topic.")).toBeVisible();
    await user.click(section().getByRole("button", { name: "Show the other 7" }));
    const main = within(screen.getByRole("main"));
    expect(main.getByRole("heading", { name: en.feeds.without.title })).toBeVisible();
    await main.findByText("Desk Software");
    // Without the folders that have none of them, and with the ones that were closed open.
    const names = main.getAllByRole("treeitem").map((row) => nameOf(row));
    expect(names).toEqual(["Programming", "En español", "Cuaderno de Código", "El Faro Técnico", "Desk Software", "Oficina Digital", "دفتر البرمجة", "Old Tree", "Paper Boats"]);
    expect(screen.getByRole("button", { name: "Feeds" })).toHaveFocus();
    await user.click(main.getByRole("button", { name: en.feeds.without.show_all }));
    expect((await main.findAllByText("Query Plan")).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Feeds" })).toHaveFocus();
  });

  test("closed folders are open there, and stay closed elsewhere", async () => {
    const { user } = await showTopics();
    const sidebar = within(screen.getByRole("navigation"));
    const folder = () => sidebar.getByRole("treeitem", { name: /^Programming/ });
    act(() => folder().focus());
    await user.keyboard("{ArrowLeft}");
    await user.click(section().getByRole("button", { name: "Show the other 7" }));
    const main = within(screen.getByRole("main"));
    expect(await main.findByText("El Faro Técnico")).toBeVisible();
    act(() => main.getByRole("treeitem", { name: /^Programming/ }).focus());
    await user.keyboard("{ArrowLeft}");
    expect(main.queryByText("El Faro Técnico")).toBeNull();
    await user.keyboard("{ArrowRight}");
    expect(main.getByText("El Faro Técnico")).toBeVisible();
    expect(folder()).toHaveAttribute("aria-expanded", "false");
  });

  test("Feeds in the sidebar shows all again", async () => {
    const { user } = await showTopics();
    await user.click(section().getByRole("button", { name: "Show the other 7" }));
    await user.click(screen.getByRole("button", { name: "Feeds" }));
    expect(screen.queryByRole("heading", { name: en.feeds.without.title })).toBeNull();
    expect(screen.getByRole("heading", { name: "Your feeds" })).toBeVisible();
  });

  test("a feed that gets a topic leaves the list, and the next one has the focus", async () => {
    const base = createSampleApi();
    for (const { id } of await base.feeds()) if (!["desk", "oficina", "query"].includes(id)) await base.removeFeed(id);
    const { user } = await showTopics({}, base);
    await user.click(section().getByRole("button", { name: "Show the other 2" }));
    const main = within(screen.getByRole("main"));
    for (const [name, next] of [["Desk Software", "Oficina Digital"], ["Oficina Digital", null]] as const) {
      const row = await feedRow(name);
      act(() => row.focus());
      await user.keyboard("{Shift>}{F10}{/Shift}");
      await user.click(await screen.findByRole("menuitem", { name: /^Topic: Automatic/ }));
      await user.keyboard("food{Enter}");
      await waitFor(() => expect(main.queryByText(name)).toBeNull());
      if (next) await waitFor(() => expect(document.activeElement).toHaveTextContent(next));
    }
    expect(main.getByText(en.feeds.without.none)).toBeVisible();
    await waitFor(() => expect(document.body).not.toHaveFocus());
  });

  test.each(languages)("in %s, a single feed is not counted among many", async (language, all) => {
    await i18n.changeLanguage(language);
    const { only_known, only_without, only_none } = all.settings.topics;
    let mine = [feed({ id: "query", topics: ["databases"] })];
    const { api } = await showTopics({ feeds: async () => mine });
    expect(section().getByText(only_known)).toBeVisible();
    mine = [feed({ id: "query" })];
    await announce(api);
    expect(await section().findByText(only_without)).toBeVisible();
    expect(section().getByRole("button", { name: all.settings.topics.show_only })).toBeVisible();
    mine = [feed({ id: "query", topicChoice: { type: "none" } })];
    await act(() => api.setFeedTopic("query", { type: "none" }));
    expect(await section().findByText(only_none)).toBeVisible();
    expect(section().queryByRole("button", { name: all.settings.topics.show_only })).toBeNull();
  });

  test("are without those that the user wants to have none", async () => {
    const base = createSampleApi();
    const none = { type: "none" } as const;
    await base.setFeedTopic("desk", none);
    // This one would have a topic.
    await base.setFeedTopic("query", none);
    const { api, user } = await showTopics({}, base);
    expect(section().getByText("3 of your 11 feeds have a topic. For 2 you chose “None”.")).toBeVisible();
    for (const id of ["cuaderno", "faro", "oficina", "daftar", "old_tree"]) await act(() => api.setFeedTopic(id, none));
    expect(await section().findByText("3 of your 11 feeds have a topic. For 7 you chose “None”.")).toBeVisible();
    await user.click(section().getByRole("button", { name: "Show the other one" }));
    const main = within(screen.getByRole("main"));
    expect(await main.findByText("Paper Boats")).toBeVisible();
    expect(main.queryByText("Desk Software")).toBeNull();
  });

  test("a folder has no way there to make one that would not show", async () => {
    const { user } = await showTopics();
    await user.click(section().getByRole("button", { name: "Show the other 7" }));
    const main = within(screen.getByRole("main"));
    await user.click(await main.findByRole("button", { name: "Options for Programming" }));
    expect(screen.getByRole("menuitem", { name: en.feeds.menu.rename })).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: en.folders.new_inside })).toBeNull();
  });

  test("nothing is said about them when there are none", async () => {
    await showTopics({}, await withoutFeeds());
    expect(section().queryByText(/of your/)).toBeNull();
  });
});

describe("a choice that is not stored", () => {
  test("stays on the screen, and can be tried again", async () => {
    const base = createSampleApi();
    const setTopics = vi.fn(base.setTopics).mockRejectedValueOnce("storage");
    const { api, user } = await showTopics({ setTopics }, base);
    await user.click(box("Science"));
    expect(await section().findByRole("alert")).toHaveTextContent(texts.not_stored);
    expect(box("Science")).toBeChecked();
    // Also after another screen, and after everything was loaded again.
    await user.click(goHome());
    await act(() => api.refresh());
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(box("Science")).toBeChecked();
    await user.click(section().getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(section().queryByRole("alert")).toBeNull());
    expect(box("Science")).toBeChecked();
    expect((await api.topics()).chosen).toEqual(["science"]);
  });

  test("keeps the focus while it is tried again, also in vain", async () => {
    const base = createSampleApi();
    const answers = [later<void>(), later<void>()];
    const waiting = answers.map(({ promise }) => promise);
    const setTopics = vi.fn<Api["setTopics"]>(() => waiting.shift()!).mockRejectedValueOnce("storage");
    const { user } = await showTopics({ setTopics }, base);
    await user.click(box("Science"));
    await section().findByRole("alert");
    const again = () => section().getByRole("button", { name: "Try again" });
    await tabTo(user, again);
    await user.keyboard("{Enter}");
    expect(again()).toHaveFocus();
    await act(async () => answers[0]!.reject("storage"));
    expect(await section().findByText(en.home.failed_again)).toBeVisible();
    expect(again()).toHaveFocus();
    expect(box("Science")).toBeChecked();
    await user.keyboard("{Enter}");
    await act(async () => answers[1]!.resolve());
    await waitFor(() => expect(section().queryByRole("alert")).toBeNull());
    expect(section().getByRole("heading", { name: texts.title })).toHaveFocus();
  });

  test("is told where it can be seen, also with a long list", async () => {
    await showTopics({ setTopics: () => Promise.reject("storage") }).then(({ user }) => user.click(box("Programming")));
    // jsdom has no layout.
    expect((await section().findByRole("alert")).parentElement).toHaveClass("sticky", "bottom-0", "bg-background");
  });

  test("does not come back over the topics of the first run", async () => {
    const base = await withoutFeeds();
    const setTopics = vi.fn(base.setTopics).mockRejectedValueOnce("storage");
    const { api, user } = await showTopics({ setTopics }, base);
    await user.click(box("Science"));
    await section().findByRole("alert");
    await user.click(goHome());
    await user.click(await screen.findByRole("checkbox", { name: "Food" }));
    await user.click(screen.getByRole("button", { name: en.starter.start }));
    await screen.findByText(/added/);
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(section().queryByRole("alert")).toBeNull();
    expect(box("Food")).toBeChecked();
    expect(box("Science")).not.toBeChecked();
    expect((await api.topics()).chosen).toEqual(["food"]);
  });

  test("goes along with the next one", async () => {
    const base = createSampleApi();
    const setTopics = vi.fn(base.setTopics).mockRejectedValueOnce("storage");
    const { api, user } = await showTopics({ setTopics }, base);
    await user.click(box("Science"));
    await section().findByRole("alert");
    await user.click(box("Food"));
    await waitFor(async () => expect((await api.topics()).chosen).toEqual(["science", "food"]));
    await waitFor(() => expect(section().queryByRole("alert")).toBeNull());
  });

  test("is told in a message to who left meanwhile", async () => {
    const answer = later<void>();
    const { user } = await showTopics({ setTopics: () => answer.promise });
    await user.click(box("Science"));
    await user.click(goHome());
    await act(async () => answer.reject("storage"));
    expect(await screen.findByText(texts.not_stored)).toBeVisible();
  });
});

test("an older choice that is not stored does not win over a newer one", async () => {
  const answers = [later<void>(), later<void>()];
  const waiting = answers.map(({ promise }) => promise);
  const { user } = await showTopics({ setTopics: () => waiting.shift()! });
  await user.click(box("Science"));
  await user.click(box("Food"));
  await act(async () => answers[0]!.reject("storage"));
  expect(section().queryByRole("alert")).toBeNull();
  expect(box("Science")).toBeChecked();
  expect(box("Food")).toBeChecked();
  await act(async () => answers[1]!.resolve());
  expect(section().queryByRole("alert")).toBeNull();
});

test("quick choices all count", async () => {
  const answers = [later<void>(), later<void>()];
  const promises = answers.map(({ promise }) => promise);
  const setTopics = vi.fn<Api["setTopics"]>(() => promises.shift()!);
  const { user } = await showTopics({ setTopics });
  await user.click(box("Science"));
  await user.click(box("Food"));
  await act(async () => answers[0]!.resolve());
  await waitFor(() => expect(setTopics).toHaveBeenLastCalledWith(["science", "food"]));
  expect(box("Science")).toBeChecked();
  expect(box("Food")).toBeChecked();
  await act(async () => answers[1]!.resolve());
});

test("topics that fail to load can be tried again", async () => {
  const base = createSampleApi();
  const topics = vi.fn(base.topics).mockRejectedValueOnce("storage");
  const { user } = showMain({ topics }, "one_list", base);
  await user.click(screen.getByRole("button", { name: "Settings" }));
  expect(await section().findByRole("alert")).toHaveTextContent(texts.load_failed);
  await user.click(section().getByRole("button", { name: "Try again" }));
  expect(await section().findByRole("checkbox", { name: "Science" })).toBeVisible();
  expect(section().getByRole("heading", { name: texts.title })).toHaveFocus();
});

test.each(languages)("in %s, topics have their names", async (language, all) => {
  await i18n.changeLanguage(language);
  const { user } = await showTopics();
  const names = { en: "Science", es: "Ciencia", pt: "Ciência" };
  await user.click(box(names[language]));
  expect(box(names[language])).toBeChecked();
  expect(section().getByText(all.settings.topics.text)).toBeVisible();
  expect(section().getByRole("button", { name: i18n.t("settings.topics.find", { topic: names[language] }) })).toBeVisible();
});

test("the screen says what a choice does, what a topic belongs to and what the numbers are", async () => {
  await showTopics();
  const text = section().getByText(texts.text);
  expect(text).toHaveTextContent(/The next picks and “Show more” follow your choice/);
  expect(text).toHaveTextContent(/A topic belongs to a feed, so all its articles count/);
  expect(text).toHaveTextContent(/The numbers are feeds that you follow/);
  // Until the day is closed they can change.
  expect(text).not.toHaveTextContent(/stay/);
});

describe("names of others", () => {
  const names = ["W".repeat(400), "مواضيع كثيرة", "a\u202Eb\u2066c<b>", "\u200B"];
  const all = names.map((name, i): CatalogueTopic => ({ id: `t${i}`, parent: null, name: { en: name, es: name, pt: name } }));
  const topics = async (): Promise<Topics> => ({ all, chosen: ["t0", "gone"], suggested: ["t1", "unknown"], feeds: { t0: 1234 }, without: ["nobody"] });

  test("are text that keeps to its own direction and breaks where it must", async () => {
    await showTopics({ topics });
    const boxes = section().getAllByRole("checkbox");
    expect(boxes).toHaveLength(names.length);
    names.forEach((name, i) => {
      const shown = document.getElementById(boxes[i]!.getAttribute("aria-labelledby")!)!;
      expect(shown.textContent).toBe(name);
      expect(shown.querySelector("bdi")).toHaveTextContent(name.trim(), { normalizeWhitespace: false });
      // jsdom has no layout. With the largest letters a long word has to break too.
      expect(shown).toHaveClass("min-w-0", "wrap-anywhere");
    });
    expect(boxes[0]).toHaveAccessibleDescription("1,234 feeds");
    expect(section().queryByText("unknown")).toBeNull();
    // A feed that is not there any more is not counted.
    expect(section().getByText("4 of your 11 feeds have a topic.")).toBeVisible();
  });
});
