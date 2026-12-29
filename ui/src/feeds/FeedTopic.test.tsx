import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api, FeedInfo } from "../api";
import { createSampleApi } from "../api/sample";
import { feed, later, setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { feedRow, languages, options, showFeeds } from "./testing";

setUpBrowser();

const { menu, topic } = en.feeds;

async function openMenu(title: string, ...args: Parameters<typeof showFeeds>) {
  const shown = await showFeeds(...args);
  // The names come with the topics.
  await act(async () => {});
  await shown.user.click(await options(title));
  return shown;
}
const item = (name: string | RegExp) => screen.getByRole("menuitem", { name });
const choice = (name: string | RegExp) => screen.getByRole("option", { name });
const stored = async (api: Api, id: string) => (await api.feeds()).find((other) => other.id === id)!;
const labelOf = (feeds: FeedInfo[]) => openMenu(feeds[0]!.title, { feeds: async () => feeds });

describe("the menu says the topic", () => {
  test.each<[string, Partial<FeedInfo>]>([
    ["Topic: Automatic (Databases)…", { topics: ["databases"] }],
    ["Topic: Automatic (Programming, Food)…", { topics: ["programming", "food"] }],
    ["Topic: Automatic (none)…", {}],
    ["Topic: None…", { topicChoice: { type: "none" } }],
    ["Topic: Space…", { topics: ["space"], topicChoice: { type: "topic", id: "space" } }],
    // A newer version may have more topics.
    ["Topic: Automatic (none)…", { topics: ["unheard_of"] }],
    [menu.topic, { topicChoice: { type: "topic", id: "unheard_of" } }],
  ])("%s", async (name, changes) => {
    await labelOf([feed(changes)]);
    expect(item(name)).toBeEnabled();
  });
});

test("a topic is chosen with only the keyboard, and shows at once", async () => {
  const base = createSampleApi();
  const answer = later<void>();
  const setFeedTopic = vi.fn(() => answer.promise);
  const { user } = await showFeeds({ setFeedTopic }, "one_list", base);
  const row = await feedRow("Query Plan");
  await act(async () => {});
  act(() => row.focus());
  await user.keyboard("{Shift>}{F10}{/Shift}");
  item(/^Topic: Automatic \(Databases\)/).focus();
  await user.keyboard("{Enter}");
  const dialog = await screen.findByRole("dialog", { name: "Topic of Query Plan" });
  expect(within(dialog).getByRole("combobox")).toHaveFocus();
  // Accents and case do not matter, and the name of the first level finds those below it.
  await user.keyboard("SCIENCE sp");
  expect(screen.getAllByRole("option")).toHaveLength(1);
  await user.keyboard("{Enter}");
  expect(setFeedTopic).toHaveBeenCalledExactlyOnceWith("query", { type: "topic", id: "space" });
  expect(screen.queryByRole("dialog")).toBeNull();
  await waitFor(() => expect(row).toHaveFocus());
  await user.click(await options("Query Plan"));
  expect(item("Topic: Space…")).toBeVisible();
  await act(async () => answer.resolve());
});

test("the list has Automatic, None and every topic, and marks the current one", async () => {
  const { user } = await openMenu("Query Plan");
  await user.click(item(/^Topic/));
  await screen.findByRole("dialog");
  expect(screen.getAllByRole("option").map((one) => one.textContent)).toEqual([
    `Automatic (Databases)${topic.current}`, topic.none,
    "Programming", "Programming / Databases", "Science", "Science / Space", "News", "Food",
  ]);
  expect(choice(/^Automatic/)).toHaveAttribute("aria-selected", "true");
});

test("None and Automatic are ways back", async () => {
  const { api, user } = await openMenu("Query Plan");
  await user.click(item(/^Topic/));
  await user.click(choice(topic.none));
  await waitFor(async () => expect(await stored(api, "query")).toMatchObject({ topics: [], topicChoice: { type: "none" } }));
  await user.click(await options("Query Plan"));
  await user.click(item("Topic: None…"));
  expect(choice(new RegExp(`^None`))).toHaveAttribute("aria-selected", "true");
  await user.click(choice(topic.automatic));
  await waitFor(async () => expect(await stored(api, "query")).toMatchObject({ topics: ["databases"], topicChoice: { type: "automatic" } }));
});

test("after a possible new owner the menu says why there is no topic, until one is chosen", async () => {
  const base = createSampleApi();
  await base.retryFeed("molino", true);
  const { user } = await openMenu("El Molino", {}, "one_list", base);
  expect(item(/^Topic: Automatic \(none\)/)).toHaveAccessibleDescription(menu.lost_topic);
  await user.click(item(/^Topic/));
  await user.click(choice("News"));
  await user.click(await options("El Molino"));
  expect(item("Topic: News…")).not.toHaveAccessibleDescription();
  expect(screen.queryByText(menu.lost_topic)).toBeNull();
});

test("the reason goes at once, before the topic is stored", async () => {
  const base = createSampleApi();
  await base.retryFeed("molino", true);
  const answer = later<void>();
  const { user } = await openMenu("El Molino", { setFeedTopic: () => answer.promise }, "one_list", base);
  await user.click(item(/^Topic/));
  await user.click(choice("News"));
  await user.click(await options("El Molino"));
  expect(item("Topic: News…")).not.toHaveAccessibleDescription();
  await act(async () => answer.resolve());
});

test("a topic that is not stored is taken back, with a message", async () => {
  const { user } = await openMenu("Query Plan", { setFeedTopic: () => Promise.reject("storage") });
  await user.click(item(/^Topic/));
  await user.click(choice("News"));
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  await user.click(await options("Query Plan"));
  expect(item("Topic: Automatic (Databases)…")).toBeVisible();
});

test("without the list of topics nothing can be chosen", async () => {
  await openMenu("Query Plan", { topics: () => Promise.reject("storage") });
  expect(item(menu.topic)).toHaveAttribute("aria-disabled", "true");
});

test.each(languages)("in %s, the words are those of the language", async (language, all) => {
  await i18n.changeLanguage(language);
  const names = { en: "Databases", es: "Bases de datos", pt: "Bancos de dados" };
  const { user } = await openMenu("Query Plan");
  await user.click(item(new RegExp(names[language])));
  expect(choice(all.feeds.topic.none)).toBeVisible();
  expect(choice(new RegExp(`${names[language]}$`))).toBeVisible();
});

test("the name of a feed is text of others also in the title of the list", async () => {
  const name = `\u202E${"ab".repeat(200)}<img src=x>`;
  await labelOf([feed({ title: name })]);
  act(() => item(/^Topic/).click());
  const heading = (await screen.findByRole("dialog")).querySelector("h2 bdi")!;
  expect(heading.textContent!.length).toBeLessThan(90);
  expect(document.querySelector("img[src=x]")).toBeNull();
});
