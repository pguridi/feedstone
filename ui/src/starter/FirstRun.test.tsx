import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api } from "../api";
import { createSampleApi } from "../api/sample";
import { field, showFeeds } from "../feeds/testing";
import { setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

/** The sample data before anything was added. */
async function showFirstRun(changes: Partial<Api> = {}) {
  const base = createSampleApi([]);
  for (const { id } of await base.feeds()) await base.removeFeed(id);
  const shown = await showFeeds(changes, "one_list", base);
  await screen.findByRole("heading", { name: i18n.t("starter.title") });
  return shown;
}

const box = (name: string) => screen.findByRole("checkbox", { name });
const start = () => screen.getByRole("button", { name: i18n.t("starter.start") });

test("without feeds there are topics, a field for an address, and the import", async () => {
  await showFirstRun();
  expect(await box("Programming")).not.toBeChecked();
  expect(field()).toHaveFocus();
  expect(screen.getByRole("button", { name: en.feeds.move.import })).toBeVisible();
});

test("with feeds, there are no topics", async () => {
  await showFeeds();
  await screen.findByText("Query Plan");
  expect(screen.queryByText(en.starter.title)).toBeNull();
});

describe.each([["en", en, "English"], ["es", es, "Español"], ["pt", pt, "Português (Brasil)"]] as const)("in %s", (language, texts, name) => {
  test("the language of the app is chosen, and the topics have names", async () => {
    await i18n.changeLanguage(language);
    await showFirstRun();
    const languages = within(screen.getByRole("group", { name: texts.starter.languages }));
    expect(languages.getAllByRole("checkbox", { checked: true })).toEqual([languages.getByRole("checkbox", { name })]);
    expect(await box(texts.starter.topics.science)).toBeVisible();
  });

  test("every topic of the bundled list has a name", () => {
    expect(Object.keys(texts.starter.topics)).toEqual(
      ["programming", "web", "ai", "security", "linux", "tech_news", "science", "space"]);
  });
});

test("each topic says how many feeds it has in the chosen languages", async () => {
  const { user } = await showFirstRun();
  expect(await box("Programming")).toHaveAccessibleDescription("1 feed");
  await user.click(await box("Español"));
  expect(await box("Programming")).toHaveAccessibleDescription("2 feeds");
  expect(await box("Science")).toHaveAccessibleDescription("2 feeds");
  await user.click(await box("English"));
  expect(await box("Space")).toHaveAccessibleDescription(en.starter.none);
  expect(await box("Space")).toBeDisabled();
});

test("Start needs a topic with a feed", async () => {
  const { user } = await showFirstRun();
  expect(await box("Space")).toBeVisible();
  expect(start()).toBeDisabled();
  await user.click(await box("Space"));
  expect(start()).toBeEnabled();
  // Nothing is left of what was chosen.
  await user.click(await box("English"));
  expect(start()).toBeDisabled();
  await user.click(await box("English"));
  expect(await box("Space")).toBeChecked();
  expect(start()).toBeEnabled();
});

test("Start adds the feeds, and Home says that articles are on their way", async () => {
  const addStarter = vi.fn(async () => 4);
  const { user } = await showFirstRun({ addStarter });
  await user.click(await box("Programming"));
  await user.click(await box("Science"));
  await user.click(await box("Español"));
  await user.click(start());
  expect(addStarter).toHaveBeenCalledExactlyOnceWith(["programming", "science"], ["en", "es"]);
  expect(await screen.findByText("4 feeds were added. Their articles are on their way.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Home" })).toHaveAttribute("aria-current", "page");
});

test("a failure says so, and what was chosen stays", async () => {
  const { user } = await showFirstRun({ addStarter: () => Promise.reject("storage") });
  await user.click(await box("Space"));
  await user.click(start());
  expect(await screen.findByRole("alert")).toHaveTextContent(en.starter.failed);
  expect(await box("Space")).toBeChecked();
});

test("topics that fail to load can be tried again, and the rest works meanwhile", async () => {
  let isBroken = true;
  const { starterTopics: topics } = createSampleApi();
  const starterTopics: Api["starterTopics"] = async () => (isBroken ? Promise.reject("storage") : topics());
  const { user } = await showFirstRun({ starterTopics });
  expect(await screen.findByRole("alert")).toHaveTextContent(en.starter.load_failed);
  expect(field()).toBeEnabled();
  isBroken = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await box("Programming")).toBeVisible();
});

test("a topic that this version does not know is left out", async () => {
  await showFirstRun({
    starterTopics: async () => ["space", "constructor", "gardening"].map((id) => ({ id, feeds: [{ title: "A", language: "en" as const }] })),
  });
  await box("Space");
  const topics = within(screen.getByRole("group", { name: en.starter.topics_title }));
  expect(topics.getAllByRole("checkbox")).toHaveLength(1);
});

test("the first feed that is added by its address takes the place of the topics", async () => {
  const { user } = await showFirstRun();
  await user.type(field(), "new.example{Enter}");
  await waitFor(() => expect(screen.queryByText(en.starter.title)).toBeNull());
  expect(screen.getByText("new.example was added.")).toBeVisible();
  expect(field()).toHaveFocus();
});
