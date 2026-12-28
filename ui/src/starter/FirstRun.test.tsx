import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { field, showFeeds } from "../feeds/testing";
import { goSearch, later, setUpBrowser, withoutFeeds } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

async function showFirstRun(changes: Partial<Api> = {}) {
  const shown = await showFeeds(changes, "one_list", await withoutFeeds());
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

describe("a slow Start", () => {
  async function leave() {
    const answer = later<number>();
    const addStarter = vi.fn(() => answer.promise);
    const { user } = await showFirstRun({ addStarter });
    await user.click(await box("Español"));
    await user.click(await box("Programming"));
    await user.click(start());
    await user.click(goSearch());
    return { answer, user, addStarter };
  }

  test("leaves people where they went, and says that it is done", async () => {
    const { answer, user } = await leave();
    await act(async () => answer.resolve(2));
    expect(await screen.findByText(/2 feeds were added/)).toBeVisible();
    await user.keyboard("rust");
    expect(screen.getByRole("searchbox")).toHaveValue("rust");
  });

  test("cannot run twice", async () => {
    const { user, addStarter } = await leave();
    await user.click(screen.getByRole("button", { name: "Feeds" }));
    await user.click(await box("Programming"));
    await user.click(start());
    expect(addStarter).toHaveBeenCalledOnce();
  });

  test("says that it failed", async () => {
    const { answer } = await leave();
    await act(async () => answer.reject("storage"));
    expect(await screen.findByText(en.starter.failed)).toBeVisible();
    expect(screen.getByRole("searchbox")).toBeVisible();
  });
});

test("Start stores the languages that somebody reads", async () => {
  const api = await withoutFeeds();
  render(<ApiContext value={api}><App /></ApiContext>);
  await userEvent.click(await box("Português (Brasil)"));
  await userEvent.click(await box("Programming"));
  await userEvent.click(start());
  await waitFor(async () => expect((await api.settings()).reading).toEqual(["en", "pt"]));
});
