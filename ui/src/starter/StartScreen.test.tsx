import { act, screen, waitFor, within } from "@testing-library/react";
import type { UserEvent } from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import type { Api, Card, FeedInfo } from "../api";
import { createSampleApi } from "../api/sample";
import { field } from "../feeds/testing";
import { announce, card, goFeeds, goHome, goSaved, home, later, selectedRow, setUpBrowser, showMain, title, withoutFeeds } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";

setUpBrowser();

async function showStart(changes: Partial<Api> = {}, layout = "one_list") {
  const shown = showMain(changes, layout, await withoutFeeds());
  await screen.findByRole("heading", { level: 2, name: i18n.t("starter.title") });
  return shown;
}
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
  expect(await screen.findByText("2 feeds were added.")).toBeVisible();
  expect(await screen.findByText(en.home.empty.no_articles.title)).toBeVisible();
  expect(topics()).toBeNull();
});

test("offline, Home says so after Start, and not that all is well", async () => {
  const base = await withoutFeeds();
  const feeds: Api["feeds"] = async () => (await base.feeds()).map((feed) => ({ ...feed, lastError: "network" }));
  const { user } = await showStart({ ...base, feeds, home: async () => home() });
  await user.click(await screen.findByRole("checkbox", { name: "Programming" }));
  await user.click(screen.getByRole("button", { name: en.starter.start }));
  expect(await screen.findByText(en.home.empty.offline.title)).toBeVisible();
  expect(screen.getByText(en.home.empty.offline.text)).toBeVisible();
});

test("Home shows the articles that are there while some of the new feeds do not answer", async () => {
  const base = await withoutFeeds();
  const isFollowed = async () => (await base.feeds()).length > 0;
  const { user } = await showStart({
    ...base,
    feeds: async () => (await base.feeds()).map((feed, index) => ({ ...feed, lastError: index === 0 ? null : "timeout" })),
    home: async () => home({ rest: (await isFollowed()) ? [card("first")] : [] }),
    unread: async () => ({ ...(await base.unread()), unchecked: (await isFollowed()) ? 1 : 0 }),
  });
  await user.click(await screen.findByRole("checkbox", { name: "Programming" }));
  await user.click(screen.getByRole("checkbox", { name: "Español" }));
  await user.click(screen.getByRole("button", { name: en.starter.start }));
  expect(await screen.findByText("Title first")).toBeVisible();
  expect(screen.getByText(/of 1 feeds checked/)).toBeVisible();
});

test("while feeds could not be loaded, nobody is taken for new", async () => {
  showMain({ feeds: () => Promise.reject("storage") }, "one_list", await withoutFeeds());
  expect(await screen.findByText(en.home.empty.no_articles.title)).toBeVisible();
  expect(topics()).toBeNull();
});

test("an address that was added is announced, also without news of articles", async () => {
  const { user } = await showStart({ onArticlesChanged: () => () => {} });
  await user.type(field(), "new.example{Enter}");
  expect(await screen.findByText("new.example was added.")).toBeVisible();
  await waitFor(() => expect(topics()).toBeNull());
  await user.click(goFeeds());
  expect(await within(screen.getByRole("main")).findByText("new.example")).toBeVisible();
});

test.each([
  ["an address", async (user: UserEvent) => user.type(field(), "new.example{Enter}")],
  ["an import", async (user: UserEvent) => user.click(screen.getByRole("button", { name: en.feeds.move.import }))],
])("after the first feed came with %s, the focus is on Home while there is nothing to read", async (_name, add) => {
  const { user } = await showStart({ home: async () => home() });
  await add(user);
  expect(await screen.findByText(en.home.empty.no_articles.title)).toBeVisible();
  await waitFor(() => expect(goHome()).toHaveFocus());
});

test("the first article of the first feed takes the focus, also when it comes later", async () => {
  const base = await withoutFeeds();
  let rest: Card[] = [];
  const { api, user } = await showStart({ ...base, home: async () => home({ rest }) });
  await user.type(field(), "new.example{Enter}");
  await waitFor(() => expect(goHome()).toHaveFocus());
  rest = [card("first"), card("second")];
  await announce(api);
  await waitFor(() => expect(selectedRow()).toHaveFocus());
  expect(selectedRow()).toHaveTextContent("Title first");
});

test("the first feed takes no focus from who went elsewhere", async () => {
  const added = later<FeedInfo>();
  const { api, user } = await showStart({ addFeed: () => added.promise });
  await user.type(field(), "new.example{Enter}");
  await user.click(goSaved());
  added.resolve(await createSampleApi([]).addFeed("https://new.example"));
  await announce(api);
  expect(goSaved()).toHaveFocus();
});

test("the first feed takes no focus from an element that has it", async () => {
  const base = await withoutFeeds();
  const asked = later<void>();
  const { user } = await showStart({ ...base, home: async () => home(), addFeed: (link) => asked.promise.then(() => base.addFeed(link)) });
  await user.type(field(), "new.example{Enter}");
  act(() => goSaved().focus());
  await act(async () => asked.resolve());
  await waitFor(() => expect(topics()).toBeNull());
  expect(goSaved()).toHaveFocus();
});

test("Try again loads the feeds too, so that Home offers to add the first one", async () => {
  const base = await withoutFeeds({ isSilent: true });
  let isBroken = true;
  const { user } = showMain({
    home: (cursor) => (isBroken ? Promise.reject("storage") : base.home(cursor)),
    feeds: () => (isBroken ? Promise.reject("storage") : base.feeds()),
  }, "one_list", base);
  const again = await screen.findByRole("button", { name: en.home.try_again });
  isBroken = false;
  await user.click(again);
  expect(await screen.findByRole("heading", { level: 2, name: en.starter.title })).toBeVisible();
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
    expect(screen.getByRole("group", { name: en.feeds.move.import_title })).toHaveTextContent("No feed was added."));
  expect(topics()).toBeVisible();
});
