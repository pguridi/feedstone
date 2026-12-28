import { screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { Api } from "../api";
import { createSampleApi } from "../api/sample";
import { field } from "../feeds/testing";
import { goFeeds, goHome, goSaved, setUpBrowser, showMain } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";

setUpBrowser();

async function showStart(changes: Partial<Api> = {}, layout = "one_list") {
  const base = createSampleApi([]);
  for (const { id } of await base.feeds()) await base.removeFeed(id);
  const shown = showMain(changes, layout, base);
  await screen.findByRole("heading", { level: 2, name: i18n.t("starter.title") });
  return shown;
}
const title = () => within(screen.getByRole("main")).getByRole("heading", { level: 1 });
const topics = () => screen.queryByRole("heading", { name: en.starter.title });

test.each(["one_list", "three_panes"])("in %s, Home without feeds offers topics, an address and the import", async (layout) => {
  const { user } = await showStart({}, layout);
  expect(title()).toHaveTextContent("Home");
  expect(await screen.findByRole("checkbox", { name: "Programming" })).toBeVisible();
  expect(field()).toHaveFocus();
  expect(screen.getByRole("button", { name: en.feeds.move.import })).toBeVisible();
  // The other screens are as always.
  await user.click(goSaved());
  expect(topics()).toBeNull();
  await user.click(goHome());
  expect(await screen.findByRole("heading", { name: en.starter.title })).toBeVisible();
});

test("Start stays in Home, which then waits for the articles", async () => {
  const { user } = await showStart();
  await user.click(await screen.findByRole("checkbox", { name: "Programming" }));
  await user.click(screen.getByRole("button", { name: en.starter.start }));
  expect(await screen.findByText(/on their way/)).toBeVisible();
  expect(await screen.findByText(en.home.empty.no_articles.title)).toBeVisible();
  expect(topics()).toBeNull();
});

test("an address that was added is announced, also without news of articles", async () => {
  const { user } = await showStart({ onArticlesChanged: () => () => {} });
  await user.type(field(), "new.example{Enter}");
  expect(await screen.findByText("new.example was added.")).toBeVisible();
  await waitFor(() => expect(topics()).toBeNull());
  await user.click(goFeeds());
  expect(await screen.findByText("new.example")).toBeVisible();
});

test("an address that fails says so once, beside the field", async () => {
  const { user } = await showStart();
  await user.type(field(), "not-a-feed.example{Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.not_a_feed);
  expect(screen.queryByText(/could not be added/)).toBeNull();
  expect(topics()).toBeVisible();
});

test("an import says what it added after the topics are gone, and what it left out", async () => {
  const { user } = await showStart();
  await user.click(screen.getByRole("button", { name: en.feeds.move.import }));
  expect(await screen.findByText(/2 feeds were added.*1 was left out/)).toBeVisible();
  await waitFor(() => expect(topics()).toBeNull());
});

test("an import without a new feed says so in its place", async () => {
  const importFeeds = vi.fn(async () => ({ added: 0, present: 0, skipped: 2 }));
  const { user } = await showStart({ importFeeds });
  await user.click(screen.getByRole("button", { name: en.feeds.move.import }));
  await waitFor(() =>
    expect(screen.getByRole("group", { name: en.feeds.move.title })).toHaveTextContent("No feed was added."));
  expect(topics()).toBeVisible();
});
