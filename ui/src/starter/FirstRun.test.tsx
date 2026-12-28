import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { sampleTopics } from "../api/sample-catalogue";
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
const seeAll = () => screen.getByRole("button", { name: i18n.t("starter.see_all") });

/** The catalogue without the Spanish feeds on food. */
const withGap: Api["catalogue"] = async () => {
  const all = await createSampleApi([]).catalogue();
  return { ...all, feeds: all.feeds.filter(({ topics, language }) => topics[0] !== "food" || language !== "es") };
};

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
    const topics = within(screen.getByRole("group", { name: texts.starter.topics_title }));
    // Only the first level, in the order of the catalogue.
    const names = sampleTopics.filter(({ parent }) => parent === null).map((topic) => topic.name[language]);
    expect(topics.getAllByRole("checkbox").map((one) => one.closest("label")!.querySelector("span")!.textContent)).toEqual(names);
    expect(seeAll()).toBeVisible();
  });
});

test("each topic says how many feeds of the first run it has, also below it, in the chosen languages", async () => {
  const { user } = await showFirstRun({ catalogue: withGap });
  // Compiler Weekly, and Query Plan on databases. Feeds that only have it as another topic do not count.
  expect(await box("Programming")).toHaveAccessibleDescription("2 feeds");
  expect(await box("Food")).toHaveAccessibleDescription("1 feed");
  await user.click(await box("Español"));
  expect(await box("Programming")).toHaveAccessibleDescription("3 feeds");
  await user.click(await box("English"));
  expect(await box("Programming")).toHaveAccessibleDescription("1 feed");
  expect(await box("Food")).toHaveAccessibleDescription(en.starter.none);
  expect(await box("Food")).toBeDisabled();
});

test("Start needs a topic with a feed", async () => {
  const { user } = await showFirstRun({ catalogue: withGap });
  expect(await box("Food")).toBeVisible();
  expect(start()).toBeDisabled();
  await user.click(await box("Food"));
  expect(start()).toBeEnabled();
  // Nothing is left of what was chosen.
  await user.click(await box("English"));
  await user.click(await box("Español"));
  expect(start()).toBeDisabled();
  await user.click(await box("English"));
  expect(await box("Food")).toBeChecked();
  expect(start()).toBeEnabled();
});

test("Start follows the feeds of the first run, and says how many were new", async () => {
  const { followCatalogue: follow } = await withoutFeeds();
  const followCatalogue = vi.fn(follow);
  const { user } = await showFirstRun({ followCatalogue });
  await user.click(await box("Programming"));
  await user.click(await box("Science"));
  await user.click(await box("Español"));
  await user.click(start());
  expect(followCatalogue).toHaveBeenCalledOnce();
  expect(followCatalogue.mock.calls[0]![0].toSorted()).toEqual(
    ["cartas_laboratorio", "compiler_weekly", "lab_letters", "orbit_report", "query_plan", "semana_codigo"]);
  expect(await screen.findByText("6 feeds were added. feedstone is asking them for articles now.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Home" })).toHaveAttribute("aria-current", "page");
});

test("no site is asked before Start", async () => {
  const base = await withoutFeeds();
  const asking = ["followCatalogue", "lookAtCatalogue", "refresh", "addFeed", "findPodcasts"] as const;
  const calls = Object.fromEntries(asking.map((name) => [name, vi.fn(base[name] as () => Promise<never>)]));
  const { user } = await showFirstRun(calls);
  await user.click(await box("Programming"));
  await user.click(await box("Español"));
  await user.click(seeAll());
  await screen.findByRole("heading", { level: 1, name: en.discover.title });
  for (const name of asking) expect(calls[name], name).not.toHaveBeenCalled();
});

test.each(["{Enter}", " "])("See all feeds opens Discover with the key %j, and the focus is not lost", async (key) => {
  const { user } = await showFirstRun();
  await box("Programming");
  seeAll().focus();
  await user.keyboard(key);
  expect(await screen.findByRole("heading", { level: 1, name: en.discover.title })).toBeVisible();
  const discover = screen.getByRole("button", { name: en.discover.title });
  expect(discover).toHaveFocus();
  expect(discover).toHaveAttribute("aria-current", "page");
});

test("a held Enter does not try a failed Start again and again", async () => {
  const followCatalogue = vi.fn(() => Promise.reject("storage"));
  const { user } = await showFirstRun({ followCatalogue });
  await user.click(await box("Science"));
  start().focus();
  await user.keyboard("{Enter>}");
  await screen.findByRole("alert");
  expect(fireEvent.keyDown(start(), { key: "Enter", repeat: true })).toBe(false);
  await user.keyboard("{/Enter}");
  expect(followCatalogue).toHaveBeenCalledOnce();
  await user.keyboard("{Enter}");
  expect(followCatalogue).toHaveBeenCalledTimes(2);
});

test("a failure says so, and what was chosen stays", async () => {
  const { user } = await showFirstRun({ followCatalogue: () => Promise.reject("storage") });
  await user.click(await box("Science"));
  await user.click(start());
  expect(await screen.findByRole("alert")).toHaveTextContent(en.starter.failed);
  expect(await box("Science")).toBeChecked();
});

test("topics that fail to load can be tried again, and the rest works meanwhile", async () => {
  let isBroken = true;
  const { catalogue: load } = createSampleApi([]);
  const catalogue: Api["catalogue"] = async () => (isBroken ? Promise.reject("storage") : load());
  const { user } = await showFirstRun({ catalogue });
  expect(await screen.findByRole("alert")).toHaveTextContent(en.starter.load_failed);
  expect(field()).toBeEnabled();
  expect(screen.getByRole("button", { name: en.feeds.move.import })).toBeEnabled();
  isBroken = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await box("Programming")).toBeVisible();
});

test("without a catalogue an address can still be added", async () => {
  const { user } = await showFirstRun({ catalogue: () => Promise.reject("storage") });
  await screen.findByRole("alert");
  await user.type(field(), "new.example{Enter}");
  expect(await screen.findByText("new.example was added.")).toBeVisible();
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
    const followCatalogue = vi.fn(() => answer.promise);
    const { user } = await showFirstRun({ followCatalogue });
    await user.click(await box("Español"));
    await user.click(await box("Programming"));
    await user.click(start());
    await user.click(goSearch());
    return { answer, user, followCatalogue };
  }

  test("leaves people where they went, and says that it is done", async () => {
    const { answer, user } = await leave();
    await act(async () => answer.resolve(2));
    expect(await screen.findByText(/2 feeds were added/)).toBeVisible();
    await user.keyboard("rust");
    expect(screen.getByRole("searchbox")).toHaveValue("rust");
  });

  test("cannot run twice", async () => {
    const { user, followCatalogue } = await leave();
    await user.click(screen.getByRole("button", { name: "Feeds" }));
    await user.click(await box("Programming"));
    await user.click(start());
    expect(followCatalogue).toHaveBeenCalledOnce();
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
