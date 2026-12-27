import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { ErrorCode, FeedInfo } from "../api";
import { createSampleApi } from "../api/sample";
import { feed, setUpBrowser, showMain } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

const languages = [["en", en], ["es", es], ["pt", pt]] as const;

async function showFeeds(...args: Parameters<typeof showMain>) {
  const shown = showMain(...args);
  await shown.user.click(screen.getByRole("button", { name: i18n.t("home.views.feeds") }));
  return shown;
}

const field = () => screen.getByRole("textbox", { name: en.feeds.address });
const row = async (title: string) => (await screen.findByText(title)).closest("li")!;

/** A promise that the test settles. */
function pending<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => ([resolve, reject] = [yes, no]));
  return { promise, resolve, reject };
}

test("pasting an address shows progress, then adds the feed", async () => {
  const answer = pending<FeedInfo>();
  const added = feed({ id: "new", title: "New feed" });
  let feeds: FeedInfo[] = [feed()];
  const addFeed = vi.fn(() => answer.promise);
  const { user } = await showFeeds({ addFeed, feeds: async () => feeds });
  await user.click(field());
  await user.paste("  https://new.example/feed ");
  await user.keyboard("{Enter}");
  expect(screen.getByRole("status")).toHaveTextContent(en.feeds.adding);
  await user.keyboard("{Enter}");
  expect(addFeed).toHaveBeenCalledExactlyOnceWith("https://new.example/feed");
  feeds = [...feeds, added];
  await act(async () => answer.resolve(added));
  expect(await row("New feed")).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent("New feed was added.");
  expect(field()).toHaveValue("");
  expect(field()).toHaveFocus();
});

test("a site address without https:// is accepted", async () => {
  const addFeed = vi.fn(createSampleApi().addFeed);
  const { user } = await showFeeds({ addFeed });
  await user.type(field(), "new.example{Enter}");
  expect(addFeed).toHaveBeenCalledExactlyOnceWith("https://new.example");
});

test.each(["file:///etc/passwd", "javascript:alert(1)", "hello there", ""])(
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
  await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Query Plan was already in your feeds."));
});

const codes = Object.keys({
  not_a_feed: 1, invalid_link: 1, blocked_address: 1, not_found: 1, network: 1, timeout: 1, too_large: 1,
  refused: 1, server: 1, storage: 1,
} satisfies Record<ErrorCode, 1>) as ErrorCode[];

describe.each(languages)("in %s", (language, texts) => {
  test("each failure has its own message, when adding and in the list", () => {
    for (const messages of [texts.feeds.adding_errors, texts.feeds.failing_errors]) {
      expect(Object.keys(messages)).toEqual([...codes, "unknown"]);
      expect(new Set(Object.values(messages)).size).toBe(codes.length + 1);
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

test("a failure after leaving the screen is still told", async () => {
  const answer = pending<FeedInfo>();
  const { user } = await showFeeds({ addFeed: () => answer.promise });
  await user.type(field(), "a.example{Enter}");
  await user.click(screen.getByRole("button", { name: "Saved" }));
  await act(async () => answer.reject("timeout"));
  expect(await screen.findByText(en.feeds.adding_errors.timeout)).toBeVisible();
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
  expect(button).toHaveAttribute("aria-pressed", "false");
  const changed = vi.fn();
  api.onArticlesChanged(changed);
  await user.click(button);
  expect(button).toHaveAttribute("aria-pressed", "true");
  expect((await api.feeds()).find(({ id }) => id === "desk")).toMatchObject({ important: true });
  expect(changed).toHaveBeenCalled();
});

test("a change that is not stored is taken back, with a message", async () => {
  const no = () => Promise.reject("storage");
  const { user } = await showFeeds({ setFeedImportant: no, removeFeed: no });
  const button = within(await row("Desk Software")).getByRole("button", { name: /important/ });
  await user.click(button);
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  expect(button).toHaveAttribute("aria-pressed", "false");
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
  expect(document.activeElement).toHaveAccessibleName(/^Remove /);
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(within(await row("Query Plan")).getByRole("button", { name: /important/ })).toHaveAttribute("aria-pressed", "true");
  expect(await api.feeds()).toEqual(before);
});

test("Z undoes the last change, whether it was to a feed or an article", async () => {
  const { api, user } = showMain();
  await screen.findAllByRole("listitem");
  await user.keyboard("e");
  await user.click(screen.getByRole("button", { name: "Feeds" }));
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
  await user.click(screen.getByRole("button", { name: "Home" }));
  await user.keyboard("z");
  await waitFor(async () => expect((await api.feeds()).map(({ id }) => id)).toContain("query"));
});

test("a list requested before a removal does not bring the feed back", async () => {
  const base = createSampleApi();
  const slow = pending<FeedInfo[]>();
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

test("without feeds, the button in Home leads to the field, ready for an address", async () => {
  const { user } = showMain({ home: async () => ({ priority: [], rest: [], next: null, canShowMore: false }), feeds: async () => [] });
  await user.click(await screen.findByRole("button", { name: "Add a feed" }));
  expect(await screen.findByText(en.feeds.none)).toBeVisible();
  expect(field()).toHaveFocus();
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

test("feeds are sorted by name, without regard to case and accents", async () => {
  await showFeeds({ feeds: async () => ["Zeta", "ábaco", "beta"].map((title) => feed({ id: title, title })) });
  await screen.findByText("Zeta");
  const titles = within(screen.getByRole("main")).getAllByRole("listitem").map((item) => item.textContent);
  expect(titles.map((text) => text!.slice(0, 4))).toEqual(["ábac", "beta", "Zeta"]);
});

test("hostile names and sites are ordinary text, and only the real domain shows", async () => {
  const titles = ["<img src=x onerror=alert(1)>", "x".repeat(300), "مرحبا بالعالم", "$t(home.title) {{count}}"];
  const sites = ["javascript:alert(1)", "https://bank.example@evil.example/path", "https://xn--80ak6aa92e.example/", null];
  await showFeeds({ feeds: async () => titles.map((title, i) => feed({ id: `${i}`, title, site: sites[i]! })) });
  for (const title of titles) {
    // The site goes to the same side as the name.
    const side = (await screen.findByText(title)).closest("[dir]")!;
    expect(side).toHaveAttribute("dir", "auto");
    expect(side.contains((await row(title)).querySelector("p + p"))).toBe(true);
    expect(screen.getByRole("button", { name: `Remove ${title}` })).toBeInTheDocument();
  }
  expect(await row(titles[0]!)).not.toHaveTextContent("javascript");
  expect(within(await row(titles[1]!)).getByText("evil.example")).toBeVisible();
  expect(within(await row(titles[2]!)).getByText("xn--80ak6aa92e.example")).toBeVisible();
  expect(document.querySelector("main img, main a")).toBeNull();
});
