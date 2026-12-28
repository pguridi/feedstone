import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { FeedInfo, Unread } from "../api";
import { errorCodes as codes } from "../api/errors";
import { createSampleApi } from "../api/sample";
import { feed, goFeeds, goHome, goSaved, later, rows, setUpBrowser, setWide, showMain, title } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { feedRow as row, field, languages, news, showFeeds } from "./testing";

setUpBrowser();

test("pasting an address shows progress, then adds the feed", async () => {
  const answer = later<FeedInfo>();
  const added = feed({ id: "new", title: "New feed" });
  let feeds: FeedInfo[] = [feed()];
  const addFeed = vi.fn(() => answer.promise);
  const { user } = await showFeeds({ addFeed, feeds: async () => feeds });
  await user.click(field());
  await user.paste("  https://new.example/feed ");
  await user.keyboard("{Enter}");
  expect(news()).toHaveTextContent(en.feeds.adding);
  await user.keyboard("{Enter}");
  expect(addFeed).toHaveBeenCalledExactlyOnceWith("https://new.example/feed");
  feeds = [...feeds, added];
  await act(async () => answer.resolve(added));
  expect(await row("New feed")).toBeVisible();
  expect(news()).toHaveTextContent("New feed was added.");
  expect(field()).toHaveValue("");
  expect(field()).toHaveFocus();
});

test("each feed shows how many articles are unread, also after a change", async () => {
  let count = 3;
  const unread = vi.fn(async () => ({ feeds: { f: count }, folders: {}, unchecked: 0 }));
  const feeds = async () => [feed(), feed({ id: "g", title: "Another" })];
  const { api } = await showFeeds({ feeds, unread });
  expect(await screen.findByText("3 unread")).toBeVisible();
  expect(within(await row("Another")).queryByText(/unread/)).toBeNull();
  count = 2;
  await act(() => api.refresh());
  expect(await screen.findByText("2 unread")).toBeVisible();
  unread.mockRejectedValue("storage");
  await act(() => api.refresh());
  expect(screen.getByText("2 unread")).toBeVisible();
});

test("a site address without https:// is accepted", async () => {
  const addFeed = vi.fn(createSampleApi().addFeed);
  const { user } = await showFeeds({ addFeed });
  await user.type(field(), "new.example{Enter}");
  expect(addFeed).toHaveBeenCalledExactlyOnceWith("https://new.example");
});

test.each([
  ["feed://a.example/rss", "https://a.example/rss"],
  ["feed:a.example/rss", "https://a.example/rss"],
  ["feed:http://a.example/rss", "http://a.example/rss"],
  ["social.example/@someone", "https://social.example/@someone"],
])("%s is asked for as %s", async (text, link) => {
  const addFeed = vi.fn(createSampleApi().addFeed);
  const { user } = await showFeeds({ addFeed });
  await user.type(field(), `${text}{Enter}`);
  expect(addFeed).toHaveBeenCalledExactlyOnceWith(link);
});

test.each(["file:///etc/passwd", "javascript:alert(1)", "", "user@site.example", "mailto:user@site.example"])(
  "%j is not an address, and stays there to be corrected",
  async (text) => {
    const { user } = await showFeeds();
    await user.click(field());
    if (text) await user.paste(text);
    await user.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.invalid_link);
    expect(field()).toHaveValue(text);
    expect(field()).toBeInvalid();
    expect(field()).toHaveAccessibleDescription(new RegExp(en.feeds.adding_errors.invalid_link.slice(0, 30)));
  },
);

test("after a failure, pasting another address replaces the first one", async () => {
  const { user } = await showFeeds();
  await user.type(field(), "too-large.example{Enter}");
  expect(await screen.findByRole("alert")).toBeVisible();
  await user.paste("new.example");
  expect(field()).toHaveValue("new.example");
  expect(screen.queryByRole("alert")).toBeNull();
});

test("adding a feed again says that it was there", async () => {
  const { user } = await showFeeds();
  await screen.findByText("Query Plan");
  await user.type(field(), "query-plan.example{Enter}");
  await waitFor(() => expect(news()).toHaveTextContent("Query Plan was already in your feeds."));
});

describe.each(languages)("in %s", (language, texts) => {
  test("each failure has its own message, when adding and in the list", () => {
    for (const messages of [texts.feeds.adding_errors, texts.feeds.failing_errors]) {
      expect(Object.keys(messages)).toEqual(codes);
      expect(new Set(Object.values(messages)).size).toBe(codes.length);
    }
  });

  test("the reason of a failure is shown", async () => {
    await i18n.changeLanguage(language);
    const { user } = await showFeeds({
      feeds: async () => codes.map((lastError) => feed({ id: lastError, title: lastError, lastError })),
      addFeed: () => Promise.reject("timeout"),
    });
    for (const code of codes) {
      expect(await row(code)).toHaveTextContent(texts.feeds.failing_errors[code]);
    }
    await user.type(screen.getByRole("textbox"), "a.example{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(texts.feeds.adding_errors.timeout);
  });
});

test.each(["unknown", "constructor", new Error("https://secret.example/token"), undefined])(
  "a failure without a known code (%s) has a general message",
  async (reason) => {
    const { user } = await showFeeds({ addFeed: () => Promise.reject(reason) });
    await user.type(field(), "a.example{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.unknown);
    expect(document.body).not.toHaveTextContent("token");
  },
);

test("a failure after leaving the screen says which site, and the address waits to be corrected", async () => {
  const answer = later<FeedInfo>();
  const { user } = await showFeeds({ addFeed: () => answer.promise });
  await user.type(field(), "a.example/feed?token=secret{Enter}");
  await user.click(goHome());
  await act(async () => answer.reject("timeout"));
  expect(await screen.findByText("a.example could not be added.")).toBeVisible();
  expect(screen.getByText(en.feeds.adding_errors.timeout)).toBeVisible();
  expect(document.body).not.toHaveTextContent("secret");
  await user.click(goFeeds());
  expect(field()).toHaveValue("a.example/feed?token=secret");
  expect(screen.getByRole("alert")).toHaveTextContent(en.feeds.adding_errors.timeout);
});

test("coming back while a feed is being added shows the progress, and then the feed", async () => {
  const answer = later<FeedInfo>();
  let feeds = [feed()];
  const { user } = await showFeeds({ addFeed: () => answer.promise, feeds: async () => feeds });
  await user.type(field(), "a.example{Enter}");
  await user.click(goHome());
  await user.click(goFeeds());
  expect(news()).toHaveTextContent(en.feeds.adding);
  expect(field()).toHaveValue("a.example");
  const added = feed({ id: "new", title: "New feed" });
  feeds = [...feeds, added];
  await act(async () => answer.resolve(added));
  expect(await row("New feed")).toBeVisible();
  expect(news()).toHaveTextContent("New feed was added.");
  // It is no news the next time.
  await user.click(goHome());
  await user.click(goFeeds());
  expect(screen.queryByText("New feed was added.")).toBeNull();
});

test("a feed added after leaving the screen is told, once", async () => {
  const answer = later<FeedInfo>();
  const { user } = await showFeeds({ addFeed: () => answer.promise });
  await user.type(field(), "a.example{Enter}");
  await user.click(goSaved());
  await act(async () => answer.resolve(feed({ title: "New feed" })));
  expect(await screen.findByText("New feed was added.")).toBeVisible();
  await user.click(goFeeds());
  expect(field()).toHaveValue("");
  expect(screen.getAllByText("New feed was added.")).toHaveLength(1);
});

test("a failing feed is marked quietly, and the others are not", async () => {
  await showFeeds();
  expect(await row("Desk Software")).toHaveTextContent(en.feeds.failing_errors.timeout);
  expect(await row("Query Plan")).not.toHaveTextContent(/took too long/);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a feed can be marked important, and Home learns about it", async () => {
  const { api, user } = await showFeeds();
  const desk = within(await row("Desk Software"));
  const button = desk.getByRole("button", { name: "Mark Desk Software as important" });
  const changed = vi.fn();
  api.onArticlesChanged(changed);
  await user.click(button);
  // It says what the next click does.
  expect(button).toHaveAccessibleName("Unmark Desk Software as important");
  expect(button).toHaveAttribute("title", "Unmark Desk Software as important");
  expect((await api.feeds()).find(({ id }) => id === "desk")).toMatchObject({ important: true });
  expect(changed).toHaveBeenCalled();
});

test("a change that is not stored is taken back, with a message", async () => {
  const no = () => Promise.reject("storage");
  const { user } = await showFeeds({ setFeedImportant: no, removeFeed: no });
  const button = within(await row("Desk Software")).getByRole("button", { name: /important/ });
  await user.click(button);
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  expect(button).toHaveAccessibleName(/^Mark /);
  await user.click(screen.getByRole("button", { name: "Remove Desk Software" }));
  expect(await row("Desk Software")).toBeVisible();
  // There is nothing to undo.
  await waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());
});

test("a feed can be removed, and the message brings it back as it was", async () => {
  const { api, user } = await showFeeds();
  const before = await api.feeds();
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  expect(screen.queryByText("Query Plan")).toBeNull();
  expect((await api.feeds()).map(({ id }) => id)).not.toContain("query");
  // The focus stays in the list.
  expect(document.activeElement).toHaveAttribute("role", "treeitem");
  expect(document.activeElement).toHaveTextContent("Lowlevel Notes");
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(within(await row("Query Plan")).getByRole("button", { name: /^Unmark / })).toBeVisible();
  expect(await api.feeds()).toEqual(before);
});

test("the message names the removed feed", async () => {
  const { user } = await showFeeds();
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  expect(await screen.findByText("Query Plan was removed. Your saved articles stay.")).toBeVisible();
});

test("a key that is still held does nothing to the next feed", async () => {
  const { user } = await showFeeds();
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  const next = await row("Lowlevel Notes");
  expect(next).toHaveFocus();
  expect(fireEvent.keyDown(next, { key: "Enter", repeat: true })).toBe(false);
  expect(next).toBeVisible();
  expect(title()).toHaveTextContent("Feeds");
});

test("after removing the last feed, the focus goes to the field", async () => {
  let feeds = [feed({ title: "Only one" })];
  const { user } = await showFeeds({ feeds: async () => feeds, removeFeed: async () => void (feeds = []) });
  await user.click(await screen.findByRole("button", { name: "Remove Only one" }));
  expect(await screen.findByText(en.starter.title)).toBeVisible();
  expect(field()).toHaveFocus();
});

test("a failed undo says so, and can be tried again", async () => {
  const base = createSampleApi();
  const restoreFeed = vi.fn(base.restoreFeed).mockRejectedValueOnce("storage");
  const { user } = await showFeeds({ restoreFeed }, "one_list", base);
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  expect(rows().map((item) => item.textContent).join()).not.toContain("Query Plan");
  await user.keyboard("z");
  expect(await row("Query Plan")).toBeVisible();
});

test("the list is asked for again after an undo, also when nothing announces a change", async () => {
  const all = [feed({ title: "Only one" })];
  let feeds = all;
  const { user } = await showFeeds({
    feeds: async () => feeds,
    removeFeed: async () => void (feeds = []),
    restoreFeed: async () => void (feeds = all),
    onArticlesChanged: () => () => {},
  });
  await user.click(await screen.findByRole("button", { name: "Remove Only one" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await row("Only one")).toBeVisible();
});

test("an undo waits for the removal to end", async () => {
  const removal = later<void>();
  const base = createSampleApi();
  const restoreFeed = vi.fn(base.restoreFeed);
  const { user } = await showFeeds({
    restoreFeed,
    removeFeed: (id) => removal.promise.then(() => base.removeFeed(id)),
  }, "one_list", base);
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(restoreFeed).not.toHaveBeenCalled();
  await act(async () => removal.resolve());
  expect(await row("Query Plan")).toBeVisible();
});

test("changes that overlap do not show what was stored in between", async () => {
  const base = createSampleApi();
  const answers = [later<void>(), later<void>()];
  let sent = 0;
  const { user } = await showFeeds({
    removeFeed: async (id) => {
      await answers[sent++]!.promise;
      await base.removeFeed(id);
    },
  }, "one_list", base);
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  await user.click(screen.getByRole("button", { name: "Remove Desk Software" }));
  await act(async () => answers[0]!.resolve());
  expect(screen.queryByText("Query Plan")).toBeNull();
  expect(screen.queryByText("Desk Software")).toBeNull();
  await act(async () => answers[1]!.resolve());
  expect(screen.queryByText("Desk Software")).toBeNull();
});

test("two changes to one feed are stored in the order they were made", async () => {
  const first = later<void>();
  const sent: boolean[] = [];
  const { user } = await showFeeds({
    setFeedImportant: (_, important) => {
      sent.push(important);
      return sent.length === 1 ? first.promise : Promise.resolve();
    },
  });
  const star = within(await row("Desk Software")).getByRole("button", { name: /important/ });
  await user.click(star);
  await user.click(star);
  expect(sent).toEqual([true]);
  await act(async () => first.resolve());
  expect(sent).toEqual([true, false]);
});

test("a change that fails is taken back without waiting for the list", async () => {
  const base = createSampleApi();
  let feeds = base.feeds;
  const { user } = await showFeeds({ feeds: () => feeds(), removeFeed: () => Promise.reject("storage") }, "one_list", base);
  const button = await screen.findByRole("button", { name: "Remove Query Plan" });
  feeds = () => new Promise(() => {});
  await user.click(button);
  expect(await row("Query Plan")).toBeVisible();
});

test("after a change that fails, the list shows what is stored now", async () => {
  let feeds = [feed({ title: "Gone elsewhere" }), feed({ id: "g", title: "Another" })];
  const { user } = await showFeeds({
    feeds: async () => feeds,
    removeFeed: () => {
      feeds = feeds.slice(1);
      return Promise.reject("not_found");
    },
  });
  await user.click(await screen.findByRole("button", { name: "Remove Gone elsewhere" }));
  await screen.findByText(en.home.not_stored);
  await waitFor(() => expect(screen.queryByText("Gone elsewhere")).toBeNull());
  expect(await row("Another")).toBeVisible();
});

test("Z undoes the last change, whether it was to a feed or an article", async () => {
  const { api, user } = showMain({ folders: async () => [] });
  setWide(false);
  await screen.findAllByRole("listitem");
  await user.keyboard("e");
  await user.click(goFeeds());
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  await user.keyboard("z");
  expect(await row("Query Plan")).toBeVisible();
  expect((await api.home(null)).priority).toHaveLength(9);
  await user.keyboard("z");
  await waitFor(async () => expect((await api.home(null)).priority).toHaveLength(10));
});

test("Z brings back a feed after leaving the screen", async () => {
  const { api, user } = await showFeeds();
  await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
  await user.click(goHome());
  await user.keyboard("z");
  await waitFor(async () => expect((await api.feeds()).map(({ id }) => id)).toContain("query"));
});

test("a list requested before a removal does not bring the feed back", async () => {
  const base = createSampleApi();
  const slow = later<FeedInfo[]>();
  let feeds = base.feeds;
  const { api, user } = await showFeeds({ feeds: () => feeds() }, "one_list", base);
  await screen.findByText("Query Plan");
  const old = await base.feeds();
  feeds = () => slow.promise;
  await act(() => api.refresh());
  feeds = base.feeds;
  await user.click(screen.getByRole("button", { name: "Remove Query Plan" }));
  await act(async () => slow.resolve(old));
  expect(screen.queryByText("Query Plan")).toBeNull();
});

test("with feeds, the field does not take the keys", async () => {
  await showFeeds();
  await screen.findByText("Query Plan");
  expect(field()).not.toHaveFocus();
});

test("feeds that fail to load can be tried again", async () => {
  const base = createSampleApi();
  let feeds = (): Promise<FeedInfo[]> => Promise.reject("storage");
  const { user } = await showFeeds({ feeds: () => feeds() }, "one_list", base);
  expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.load_failed);
  feeds = base.feeds;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await row("Query Plan")).toBeVisible();
});

test("feeds stand in the order of the store", async () => {
  await showFeeds({ feeds: async () => ["Zeta", "ábaco", "beta"].map((title) => feed({ id: title, title })) });
  await screen.findByText("Zeta");
  const titles = screen.getAllByRole("treeitem").map((item) => item.textContent);
  expect(titles.map((text) => text.slice(0, 4))).toEqual(["Zeta", "ábac", "beta"]);
});

test("hostile names and sites are ordinary text, and only the real domain shows", async () => {
  const titles = ["<img src=x onerror=alert(1)>", "x".repeat(300), "مرحبا بالعالم", "$t(home.title) {{count}}"];
  const sites = ["javascript:alert(1)", "https://bank.example@evil.example/path", "https://xn--80ak6aa92e.example/", null];
  await showFeeds({ feeds: async () => titles.map((title, i) => feed({ id: `${i}`, title, site: sites[i]! })) });
  for (const title of titles) {
    // The site goes to the same side as the name.
    const side = (await screen.findByText(title)).closest("[dir]")!;
    expect(side).toHaveAttribute("dir", "auto");
    // WebKit keeps the side of the parent without it.
    expect(side).toHaveClass("text-start");
    expect(side.contains((await row(title)).querySelector("p + div p"))).toBe(true);
    expect(screen.getByRole("button", { name: `Remove ${title}` })).toBeInTheDocument();
  }
  expect(await row(titles[0]!)).not.toHaveTextContent("javascript");
  expect(within(await row(titles[1]!)).getByText("evil.example")).toBeVisible();
  expect(within(await row(titles[2]!)).getByText("xn--80ak6aa92e.example")).toBeVisible();
  expect(document.querySelector("main img, main a")).toBeNull();
});

test("a feed without a name goes by its domain, and never by its full address", async () => {
  const unnamed = [
    feed({ id: "a", title: " ", site: "https://a.example/feed?token=secret" }),
    feed({ id: "b", title: "", site: null, important: false }),
  ];
  const { user } = await showFeeds({ feeds: async () => unnamed, addFeed: async () => unnamed[0]! });
  expect(await screen.findByRole("button", { name: "Remove a.example" })).toBeVisible();
  // Once is enough.
  expect(screen.getAllByText("a.example")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Mark A feed without a name as important" })).toBeVisible();
  await user.type(field(), "a.example{Enter}");
  await waitFor(() => expect(news()).toHaveTextContent("a.example was already in your feeds."));
  await user.click(screen.getByRole("button", { name: "Remove a.example" }));
  expect(await screen.findByText(/^a\.example was removed\./)).toBeVisible();
  expect(document.body).not.toHaveTextContent("secret");
});

test("a very long name does not fill the message", async () => {
  const { user } = await showFeeds({ feeds: async () => [feed({ title: "x".repeat(300) })] });
  await user.click(await screen.findByRole("button", { name: /^Remove / }));
  expect((await screen.findByText(/x… was removed\./)).textContent!.length).toBeLessThan(120);
});

test("the place for news is there before the news", async () => {
  await showFeeds();
  await screen.findByText("Query Plan");
  // A screen reader can miss the text of a region that was not displayed.
  expect(news()).not.toHaveClass("empty:hidden");
});

test("a change to one feed does not render the others again", async () => {
  const { user } = await showFeeds();
  const mark = within(await row("Desk Software")).getByRole("button", { name: /important/ });
  // Each row asks for the name of its feed once more when it renders.
  // The row that was clicked becomes the stop for Tab, so the first one renders too.
  const texts = vi.spyOn(i18n.services.interpolator, "interpolate");
  await user.click(mark);
  await waitFor(() => expect(mark).toHaveAccessibleName(/^Unmark/));
  await user.type(field(), "new.example");
  const asked = texts.mock.calls.map(([, data]) => (data as { title?: string }).title);
  expect(asked).toContain("Desk Software");
  expect(asked).not.toContain("El Faro Técnico");
});

test("a private feed says so in its row", async () => {
  await showFeeds({ feeds: async () => [feed({ title: "Mine", private: true }), feed({ id: "g", title: "Open" })] });
  expect((await screen.findByText("Mine")).closest("[role=treeitem]")).toHaveTextContent("Private feed");
  expect(screen.getByText("Open").closest("[role=treeitem]")).not.toHaveTextContent("Private feed");
});

test("the number of unread articles is written as in the language", async () => {
  await showFeeds({
    feeds: async () => [feed({ title: "Busy" })],
    unread: async () => ({ feeds: { f: 12345 }, folders: {}, unchecked: 0 }),
  });
  expect(await screen.findByText("12,345 unread")).toBeVisible();
});

test("the progress of checks waits until the counts are known", async () => {
  const unread = later<Unread>();
  await showFeeds({ unread: () => unread.promise });
  await screen.findByText("Query Plan");
  expect(screen.queryByText(/checked/)).toBeNull();
  await act(async () => unread.resolve({ feeds: {}, folders: {}, unchecked: 3 }));
  expect(screen.getByText("0 of 3 feeds checked")).toBeVisible();
});

describe("when the store announces nothing by itself", () => {
  test("Home no longer has the articles of a removed feed, and has them again after the undo", async () => {
    const onlyThere = "A visual guide to B-tree page splits";
    const { user } = await showFeeds({}, "one_list", createSampleApi(undefined, { isSilent: true }));
    await user.click(await screen.findByRole("button", { name: "Remove Query Plan" }));
    await user.click(goHome());
    await waitFor(() => expect(rows().length).toBeGreaterThan(0));
    await waitFor(() => expect(screen.queryByText(onlyThere)).toBeNull());
    await user.keyboard("z");
    expect(await screen.findByText(onlyThere)).toBeVisible();
  });

  test("an import shows the new feeds", async () => {
    const { user } = await showFeeds({}, "one_list", createSampleApi(undefined, { isSilent: true }));
    await user.click(screen.getByRole("button", { name: en.feeds.move.import }));
    expect(await screen.findByText("Imported One")).toBeVisible();
  });
});
