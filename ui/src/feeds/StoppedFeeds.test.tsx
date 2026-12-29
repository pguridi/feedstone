import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { Api, ErrorCode, FeedInfo, Replacement, Stopped } from "../api";
import { createSampleApi } from "../api/sample";
import { announce, feed, goHome, later, setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import { field, languages, showFeeds } from "./testing";

setUpBrowser();

/** This year, so that no text needs the year. */
const SINCE = new Date(new Date().getFullYear(), 10, 24, 12).toISOString();
const btree: Replacement = { title: "The B-Tree", host: "b-tree.example", link: "https://b-tree.example/feed" };

const stopped = (id: string, { lastError = "server", ...changes }: Partial<Stopped> & { lastError?: ErrorCode } = {}): FeedInfo =>
  feed({ id, title: `Feed ${id}`, host: `${id}.example`, lastError, stopped: { since: SINCE, canLook: false, replacement: null, ...changes } });
const many = (count: number) => Array.from({ length: count }, (_, i) => stopped(`n${i}`));

/** Keeps these feeds, and answers with new objects each time, as Rust does. Only `refresh` tells of a change. */
function library(...all: FeedInfo[]) {
  const base = createSampleApi([], { isSilent: true });
  const removed = new Set<string>();
  const find = (id: string) => all.find((one) => one.id === id)!;
  const wake = (id: string) => Object.assign(find(id), { stopped: null, lastError: null });
  const changes = {
    unread: vi.fn(base.unread),
    feeds: vi.fn(async () => structuredClone(all.filter(({ id }) => !removed.has(id)))),
    removeFeed: vi.fn(async (id: string) => {
      if (removed.has(id)) throw "not_found";
      removed.add(id);
    }),
    restoreFeed: vi.fn(async (id: string) => void removed.delete(id)),
    retryFeed: vi.fn<Api["retryFeed"]>(async (id) => {
      throw find(id).lastError;
    }),
    findReplacement: vi.fn<Api["findReplacement"]>(async () => null),
    replaceFeed: vi.fn<Api["replaceFeed"]>(async (id) => {
      removed.add(id);
      const next = feed({ id: "new", title: btree.title });
      const wasThere = all.some((one) => one.id === "new") && !removed.has("new");
      if (!wasThere) all.push(next);
      return { feed: next, wasThere };
    }),
    undoReplace: vi.fn(async (id: string) => {
      removed.delete(id);
      if (changes.replaceFeed.mock.settledResults.some(({ value }) => !value?.wasThere)) removed.add("new");
    }),
  };
  return { removed, find, wake, changes, show: () => showFeeds(changes, "one_list", base) };
}

const section = () => screen.queryByRole("region", { name: i18n.t("feeds.stopped.title") });
const there = () => within(section()!);
const items = () => (section() ? there().queryAllByRole("listitem") : []);
const names = () => items().map((item) => item.querySelector("[data-name]")!.textContent);
const item = (id: string) => items().find((one) => one.querySelector("[data-name]")!.textContent === `Feed ${id}`)!;
const button = (id: string, name: string) => within(item(id)).getByRole("button", { name });
const buttons = (id: string) => within(item(id)).getAllByRole("button").map(({ textContent }) => textContent);
const note = (id: string) => within(item(id)).getByRole("status");
const shown = (count: number) => waitFor(() => expect(items()).toHaveLength(count));

test("without a stopped feed the screen has nothing about them", async () => {
  await library(feed()).show();
  await screen.findByRole("heading", { name: "Your feeds" });
  expect(section()).toBeNull();
  expect(screen.getByRole("main")).not.toHaveTextContent(/stopped/i);
});

test("a stopped feed has its name, its host and what it can do, and no site is asked before a click", async () => {
  const { show, changes } = library(
    stopped("a", { replacement: btree, canLook: true }), stopped("b", { canLook: true }), stopped("c"),
    stopped("d", { lastError: "other_feed", canLook: true }),
  );
  const { user } = await show();
  await shown(4);
  expect(item("a")).toHaveTextContent("a.example");
  expect(item("a")).toHaveTextContent("The catalogue has a feed of the same site: The B-Tree, b-tree.example");
  expect(buttons("a")).toEqual(["Replace", "Try again", "Remove"]);
  expect(buttons("b")).toEqual(["Look for a new address", "Try again", "Remove"]);
  expect(buttons("c")).toEqual(["Try again", "Remove"]);
  expect(buttons("d")).toEqual(["Follow it anyway", "Remove"]);
  await user.hover(button("a", "Replace"));
  for (let i = 0; i < 12; i++) await user.tab();
  for (const ask of [changes.retryFeed, changes.findReplacement, changes.replaceFeed]) expect(ask).not.toHaveBeenCalled();
});

test.each([
  ["gone", "The site says that this feed is gone for good. The feed has not worked since November 24."],
  ["not_found", "There is nothing at its address. The feed has not worked since November 24."],
  ["not_a_feed", "There is no feed at its address. The feed has not worked since November 24."],
  ["refused", "The last time, the site did not let feedstone in. The feed has not worked since November 24."],
  ["other_feed", "It may belong to somebody else now."],
  ["timeout", "The last time, the site did not answer as expected. The feed has not worked since November 24."],
  ["unknown", "The last time, the site did not answer as expected."],
  // Neither is the fault of the site.
  ["storage", "The last answer could not be saved on this computer. The feed has not worked since November 24."],
  ["blocked_address", "Its address leads to a private network, so feedstone does not open it."],
] as const)("%s has its reason", async (lastError, text) => {
  await library(stopped("a", { lastError })).show();
  await shown(1);
  expect(item("a")).toHaveTextContent(text);
});

test.each(languages)("in %s, everything about a stopped feed is in that language", async (language, texts) => {
  await i18n.changeLanguage(language);
  await library(stopped("a", { replacement: btree }), stopped("b")).show();
  await shown(2);
  const day = new Intl.DateTimeFormat(language, { day: "numeric", month: "long" }).format(new Date(SINCE));
  expect(item("a")).toHaveTextContent(`${texts.feeds.stopped.why.silent} ${texts.feeds.stopped.since.replace("{{date}}", day)}`);
  expect(item("a")).toHaveTextContent(texts.feeds.stopped.replace_effect);
  expect(buttons("a")).toEqual([texts.feeds.stopped.replace, texts.feeds.stopped.retry, texts.feeds.stopped.remove]);
  expect(section()).toHaveTextContent(texts.feeds.stopped.retry_all);
  expect(section()).not.toHaveTextContent(/\{\{|feeds\./);
});

test("trying again without success keeps the row, says so, and shows the reason of now", async () => {
  const { show, changes, find } = library(stopped("a"), stopped("b"));
  const answer = later<FeedInfo>();
  changes.retryFeed.mockImplementation(() => answer.promise);
  const { user } = await show();
  await shown(2);
  await user.click(button("a", "Try again"));
  expect(note("a")).toHaveTextContent("Asking the site");
  await user.click(button("a", "Try again"));
  expect(changes.retryFeed.mock.calls).toEqual([["a", false]]);
  find("a").lastError = "gone";
  await act(async () => answer.reject("gone"));
  await waitFor(() => expect(note("a")).toHaveTextContent("feedstone just asked, and it still does not work."));
  expect(item("a")).toHaveTextContent("gone for good");
  expect(button("a", "Try again")).toHaveFocus();
  expect(note("b")).toBeEmptyDOMElement();
});

test.each([
  ["network", /If other sites do not open either, check your internet connection/],
  ["timeout", /took too long/],
  ["refused", /The site wants no requests from feedstone right now\. Try again later/],
  ["storage", /free disk space/],
  ["other_feed", /Nothing from it was saved/],
  ["server", /still does not work/],
  // The feed is still there, so this is about its address.
  ["not_found", /still does not work/],
] as const)("a try that ends with %s says what it means", async (code, text) => {
  const { show, changes } = library(stopped("a"));
  changes.retryFeed.mockRejectedValue(code);
  const { user } = await show();
  await shown(1);
  await user.click(button("a", "Try again"));
  await waitFor(() => expect(note("a")).toHaveTextContent(text));
});

test("a feed that works again leaves the list, and the focus goes to the next one", async () => {
  const { show, changes, wake } = library(stopped("a"), stopped("b"), stopped("c"));
  changes.retryFeed.mockImplementation(async (id) => wake(id));
  const { user } = await show();
  await shown(3);
  await user.click(button("b", "Try again"));
  await waitFor(() => expect(names()).toEqual(["Feed a", "Feed c"]));
  expect(await screen.findByText("Feed b works again. feedstone checks it as before.")).toBeVisible();
  expect(item("c")).toHaveFocus();
  await user.click(button("c", "Try again"));
  await shown(1);
  expect(item("a")).toHaveFocus();
  await user.click(button("a", "Try again"));
  await waitFor(() => expect(section()).toBeNull());
  expect(screen.getByRole("heading", { name: "Your feeds" })).toHaveFocus();
});

test("a feed that became one with another leaves the list, and nothing is said to be wrong", async () => {
  const { show, changes, removed } = library(stopped("a"), stopped("b"), feed());
  changes.retryFeed.mockImplementation(async (id) => {
    removed.add(id);
    throw "not_found";
  });
  const { user } = await show();
  await shown(2);
  await user.click(button("a", "Try again"));
  await waitFor(() => expect(names()).toEqual(["Feed b"]));
  expect(document.body).not.toHaveTextContent(/still does not work|works again|could not|nothing at its address/);
  expect(document.querySelector("[data-sonner-toast]")).toBeNull();
});

test("Try all again says nothing of feeds that became one with others", async () => {
  const { show, changes, removed } = library(stopped("a"), stopped("b"), feed());
  changes.retryFeed.mockImplementation(async (id) => {
    removed.add(id);
    throw "not_found";
  });
  const { user } = await show();
  await shown(2);
  await user.click(there().getByRole("button", { name: "Try all again" }));
  await waitFor(() => expect(section()).toBeNull());
  await act(async () => {});
  expect(changes.retryFeed).toHaveBeenCalledTimes(2);
  expect(document.querySelector("[data-sonner-toast]")).toBeNull();
});

test("a feed that comes back by itself leaves the list without taking the focus", async () => {
  const { show, wake } = library(stopped("a"), stopped("b"));
  const { api, user } = await show();
  await shown(2);
  await user.click(field());
  wake("a");
  await announce(api);
  await shown(1);
  expect(field()).toHaveFocus();
  act(() => button("b", "Try again").focus());
  await announce(api);
  expect(button("b", "Try again")).toHaveFocus();
});

test("another feed at the address is followed only when the user wants", async () => {
  const { show, changes, wake } = library(stopped("a", { lastError: "other_feed" }));
  changes.retryFeed.mockImplementation(async (id) => wake(id));
  const { user } = await show();
  await shown(1);
  expect(there().queryByRole("button", { name: "Try all again" })).toBeNull();
  await user.click(button("a", "Follow it anyway"));
  await waitFor(() => expect(section()).toBeNull());
  expect(changes.retryFeed.mock.calls).toEqual([["a", true]]);
  // It may be somebody else's, so it is not the old one that works again.
  expect(await screen.findByText("feedstone follows Feed a again.")).toBeVisible();
});

test.each([false, true])("Replace, then Undo, when the other feed was there: %s", async (wasThere) => {
  const others = wasThere ? [feed({ id: "new", title: btree.title })] : [];
  const { show, changes } = library(stopped("a", { replacement: btree }), stopped("b"), ...others);
  const { user } = await show();
  await shown(2);
  await user.click(button("a", "Replace"));
  await waitFor(() => expect(names()).toEqual(["Feed b"]));
  expect(changes.replaceFeed.mock.calls).toEqual([["a", btree.link]]);
  expect(await screen.findByText("The B-Tree took its place.")).toBeVisible();
  expect(item("b")).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await shown(2);
  // In one step, because the app can be quit between two.
  expect(changes.undoReplace.mock.calls).toEqual([["a"]]);
  for (const other of [changes.removeFeed, changes.restoreFeed]) expect(other).not.toHaveBeenCalled();
  expect(within(screen.getByRole("tree")).queryAllByText("The B-Tree")).toHaveLength(wasThere ? 1 : 0);
});

test("before a click, a row says what Replace does with the folder, the settings and the articles", async () => {
  await library(stopped("a", { replacement: btree }), stopped("b", { canLook: true })).show();
  await shown(2);
  const effect = "The other feed takes over the folder and settings, unless you follow it already, and only the saved articles of this one stay.";
  expect(item("a")).toHaveTextContent(effect);
  expect(button("a", "Replace")).toHaveAccessibleDescription(`Feed a ${effect}`);
  expect(item("b")).not.toHaveTextContent("takes over");
});

test("while a feed is being replaced, neither Remove nor Remove all takes it away", async () => {
  const { show, changes } = library(stopped("a", { replacement: btree }), stopped("b"), stopped("c"));
  changes.replaceFeed.mockImplementation(() => later<never>().promise);
  const { user } = await show();
  await shown(3);
  await user.click(button("a", "Replace"));
  expect(button("a", "Remove")).toHaveAttribute("aria-disabled", "true");
  await user.click(button("a", "Remove"));
  await user.click(there().getByRole("button", { name: "Remove all" }));
  await waitFor(() => expect(names()).toEqual(["Feed a"]));
  expect(changes.removeFeed.mock.calls).toEqual([["b"], ["c"]]);
});

test("below, in all feeds, a stopped one keeps its number and says since when, without the mark of the narrow tree", async () => {
  const { show, changes } = library(stopped("a"), feed());
  changes.unread.mockResolvedValue({ feeds: { a: 3 }, folders: {}, unchecked: 0 });
  await show();
  await shown(1);
  const wide = within(screen.getByRole("main")).getByRole("tree");
  await waitFor(() => expect(within(wide).getByRole("treeitem", { name: "Feed a 3 unread" })).toHaveTextContent("Not working since November 24"));
  expect(wide).not.toHaveTextContent("stopped working");
});

test("each button says of which feed it is", async () => {
  await library(stopped("a", { canLook: true }), stopped("b", { lastError: "other_feed" })).show();
  await shown(2);
  for (const id of ["a", "b"])
    for (const one of within(item(id)).getAllByRole("button")) expect(one).toHaveAccessibleDescription(`Feed ${id}`);
});

test("an Undo of Replace that failed can be repeated", async () => {
  const { show, changes } = library(stopped("a", { replacement: btree }), feed());
  changes.undoReplace.mockRejectedValueOnce("storage");
  const { user } = await show();
  await shown(1);
  await user.click(button("a", "Replace"));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  await user.keyboard("{Control>}z{/Control}");
  await shown(1);
});

test("a replacement that fails changes nothing, and says why", async () => {
  const { show, changes } = library(stopped("a", { replacement: btree }));
  changes.replaceFeed.mockRejectedValue("timeout");
  const { user } = await show();
  await shown(1);
  await user.click(button("a", "Replace"));
  await waitFor(() => expect(note("a")).toHaveTextContent(
    "The other feed could not be added, so nothing changed. The site took too long to answer. Try again later."));
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(button("a", "Replace")).toHaveFocus();
});

test("the site is asked for a new address after a click, and what it names can take the place", async () => {
  const { show, changes } = library(stopped("a", { canLook: true }), stopped("b", { canLook: true }));
  changes.findReplacement.mockImplementation(async (id) => (id === "a" ? btree : null));
  const { user } = await show();
  await shown(2);
  await user.click(button("b", "Look for a new address"));
  await waitFor(() => expect(note("b")).toHaveTextContent("No other feed was found on the site."));
  await user.click(button("a", "Look for a new address"));
  await waitFor(() => expect(item("a")).toHaveTextContent("The site names this feed: The B-Tree, b-tree.example"));
  expect(button("a", "Replace")).toHaveFocus();
  expect(changes.replaceFeed).not.toHaveBeenCalled();
  await user.click(button("a", "Replace"));
  await shown(1);
  expect(changes.replaceFeed.mock.calls).toEqual([["a", btree.link]]);
});

test.each(languages)("in %s, a search says whether the site leads nowhere, or names a feed of no use", async (language, texts) => {
  await i18n.changeLanguage(language);
  const { show, changes } = library(stopped("a", { canLook: true }), stopped("b", { canLook: true }));
  changes.findReplacement.mockImplementation((id) => Promise.reject(id === "a" ? "blocked_address" : "not_a_feed"));
  const { user } = await show();
  await shown(2);
  for (const id of ["a", "b"]) await user.click(button(id, texts.feeds.stopped.look));
  await waitFor(() => expect(note("a")).toHaveTextContent(texts.feeds.stopped.why.blocked_address));
  await waitFor(() => expect(note("b")).toHaveTextContent(texts.feeds.stopped.unusable));
});

test.each(languages)("in %s, a private feed says that the other one becomes private too", async (language, texts) => {
  await i18n.changeLanguage(language);
  await library({ ...stopped("a", { replacement: btree }), private: true }, stopped("b", { replacement: btree })).show();
  await shown(2);
  expect(texts.feeds.stopped.replace_private).toBeTruthy();
  expect(item("a")).toHaveTextContent(texts.feeds.stopped.replace_private);
  expect(button("a", texts.feeds.stopped.replace)).toHaveAccessibleDescription(new RegExp(texts.feeds.stopped.replace_private));
  expect(item("b")).not.toHaveTextContent(texts.feeds.stopped.replace_private);
});

test("a site that does not answer the search for a new address says so", async () => {
  const { show, changes } = library(stopped("a", { canLook: true }));
  changes.findReplacement.mockRejectedValue("server");
  const { user } = await show();
  await shown(1);
  await user.click(button("a", "Look for a new address"));
  await waitFor(() => expect(note("a")).toHaveTextContent("The site did not answer as expected."));
  expect(button("a", "Look for a new address")).toHaveFocus();
});

test("hostile names stay text, and never hide the host of a replacement", async () => {
  const title = `<img src=x onerror=alert(1)> \u202Egnp.${"x".repeat(300)}`;
  const { show } = library({ ...stopped("a", { replacement: { ...btree, title } }), title });
  await show();
  await shown(1);
  expect(section()!.querySelector("img")).toBeNull();
  const [name, host] = items()[0]!.querySelectorAll("[data-replacement] bdi");
  expect([...name!.textContent].length).toBeLessThan(70);
  expect(host).toHaveTextContent("b-tree.example");
});

test("a held key asks and replaces once, and a double click removes one feed", async () => {
  const { show, changes } = library(stopped("a", { replacement: btree }), stopped("b"), stopped("c"));
  changes.retryFeed.mockRejectedValue("server");
  const { user } = await show();
  await shown(3);
  for (const [id, name] of [["b", "Try again"], ["a", "Replace"]] as const) {
    const pressed = button(id, name);
    act(() => pressed.focus());
    // A key that is held repeats, and its default is the click.
    for (let i = 0; i < 5; i++) if (fireEvent.keyDown(pressed, { key: "Enter", repeat: i > 0 })) await act(async () => pressed.click());
  }
  expect(changes.retryFeed).toHaveBeenCalledOnce();
  expect(changes.replaceFeed).toHaveBeenCalledOnce();
  await shown(2);
  fireEvent.click(button("b", "Remove"), { detail: 1 });
  await shown(1);
  fireEvent.click(button("c", "Remove"), { detail: 2 });
  await user.tab();
  expect(names()).toEqual(["Feed c"]);
});

test("Remove takes one feed away, and Undo brings it back as it was", async () => {
  const { show } = library(stopped("a"), stopped("b"));
  const { user } = await show();
  await shown(2);
  await user.click(button("a", "Remove"));
  await shown(1);
  expect(await screen.findByText("Feed a was removed. Your saved articles stay.")).toBeVisible();
  expect(item("b")).toHaveFocus();
  // One feed needs no button for all.
  expect(there().queryByRole("button", { name: "Remove all" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await shown(2);
});

test("Remove all of 60 when one fails: the others are gone, it says so, and one Undo brings all back", async () => {
  const { show, changes, removed } = library(...many(60), feed());
  const remove = changes.removeFeed.getMockImplementation()!;
  changes.removeFeed.mockImplementation(async (id) => (id === "n7" ? Promise.reject("storage") : remove(id)));
  changes.restoreFeed.mockRejectedValueOnce("storage");
  const { user } = await show();
  await shown(5);
  await user.click(there().getByRole("button", { name: "Remove all" }));
  await waitFor(() => expect(names()).toEqual(["Feed n7"]));
  expect(await screen.findByText(
    "59 feeds were removed. Your saved articles stay. 1 feed could not be removed and is still here.")).toBeVisible();
  expect(removed.size).toBe(59);
  await user.click(screen.getByRole("button", { name: "Undo" }));
  // One did not come back, so Undo is still offered.
  await waitFor(() => expect(removed.size).toBe(1));
  await screen.findByText("This could not be saved. Try again.");
  await user.keyboard("{Control>}z{/Control}");
  await waitFor(() => expect(removed.size).toBe(0));
});

test("when nothing could be removed, it says only that", async () => {
  const { show, changes } = library(...many(2));
  changes.removeFeed.mockRejectedValue("storage");
  const { user } = await show();
  await shown(2);
  await user.click(there().getByRole("button", { name: "Remove all" }));
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  await shown(2);
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("five rows are shown until the user wants all, and the first new one gets the focus", async () => {
  const { show } = library(...many(40));
  const { user } = await show();
  await shown(5);
  await user.click(there().getByRole("button", { name: "Show all" }));
  await shown(40);
  expect(item("n5")).toHaveFocus();
  expect(there().queryByRole("button", { name: "Show all" })).toBeNull();
});

/** Lets the test answer each try. */
function answering({ changes, wake }: ReturnType<typeof library>) {
  const waiting: { id: string; works: () => Promise<void>; fails: (code?: ErrorCode) => Promise<void> }[] = [];
  changes.retryFeed.mockImplementation((id) => {
    const { promise, resolve, reject } = later<FeedInfo>();
    waiting.push({ id, works: () => act(async () => resolve(wake(id))), fails: (code = "server") => act(async () => reject(code)) });
    return promise;
  });
  return waiting;
}
const asked = (waiting: { id: string }[], ...ids: string[]) => waitFor(() => expect(waiting.map(({ id }) => id)).toEqual(ids));
const retryAll = () => there().getByRole("button", { name: "Try all again" });

test("Try all again asks one after the other, shows how far it is, and says how it ended", async () => {
  const all = library(stopped("a"), stopped("b"), stopped("x", { lastError: "other_feed" }), stopped("c"));
  const waiting = answering(all);
  const { user } = await all.show();
  await shown(4);
  await user.click(retryAll());
  await asked(waiting, "a");
  expect(section()).toHaveTextContent("0 of 3 feeds checked");
  expect(there().getByRole("progressbar")).toHaveAttribute("max", "3");
  await waiting[0]!.works();
  await asked(waiting, "a", "b");
  expect(names()).toEqual(["Feed b", "Feed x", "Feed c"]);
  expect(section()).toHaveTextContent("1 of 3 feeds checked");
  await waiting[1]!.fails();
  // The one that waits for a decision of the user is not asked.
  await asked(waiting, "a", "b", "c");
  await waiting[2]!.fails();
  expect(await screen.findByText("1 feed works again.")).toBeVisible();
  expect(there().queryByRole("progressbar")).toBeNull();
  expect(retryAll()).toHaveFocus();
  expect(all.changes.retryFeed.mock.calls.every(([, accept]) => !accept)).toBe(true);
});

test("while nothing comes back, neither Try all again nor a search for an address loads the whole window again", async () => {
  const { show, changes } = library(stopped("a", { canLook: true }), stopped("b"), stopped("c"));
  changes.retryFeed.mockRejectedValue("server");
  const { user } = await show();
  await shown(3);
  await waitFor(() => expect(changes.unread).toHaveBeenCalled());
  const before = changes.unread.mock.calls.length;
  await user.click(retryAll());
  await screen.findByText("None of them works again yet.");
  await user.click(button("a", "Look for a new address"));
  await waitFor(() => expect(note("a")).toHaveTextContent("No other feed was found on the site."));
  expect(changes.unread).toHaveBeenCalledTimes(before);
});

test("Try all again can be stopped, and asks no more after the one on its way", async () => {
  const all = library(...many(40));
  const waiting = answering(all);
  const { user } = await all.show();
  await shown(5);
  // For screen readers it is there before its text, because they can miss that of a region that just appeared.
  const progress = there().getAllByRole("status").find((one) => !one.closest("li"))!;
  expect(progress).toBeEmptyDOMElement();
  await user.click(retryAll());
  await asked(waiting, "n0");
  expect(progress).toHaveTextContent("0 of 40 feeds checked");
  await waiting[0]!.fails();
  await asked(waiting, "n0", "n1");
  await user.click(there().getByRole("button", { name: "Stop" }));
  expect(progress).toHaveTextContent("Stopping after this one");
  await waiting[1]!.fails();
  expect(await screen.findByText("Stopped after 2 of 40 feeds. None of them works again yet.")).toBeVisible();
  await waitFor(() => expect(retryAll()).toHaveFocus());
  expect(waiting).toHaveLength(2);
});

test("Try all again goes on when the user leaves the screen, and is still there after coming back", async () => {
  const all = library(...many(3));
  const waiting = answering(all);
  const { user } = await all.show();
  await shown(3);
  await user.click(retryAll());
  await asked(waiting, "n0");
  await user.click(goHome());
  await waiting[0]!.fails("network");
  await asked(waiting, "n0", "n1");
  await user.click(screen.getByRole("button", { name: "Feeds" }));
  await shown(3);
  expect(section()).toHaveTextContent("1 of 3 feeds checked");
  await user.click(goHome());
  await waiting[1]!.fails("network");
  await asked(waiting, "n0", "n1", "n2");
  await waiting[2]!.fails("network");
  expect(await screen.findByText("None of them could be reached. If other sites do not open either, check your internet connection.")).toBeVisible();
});

test("Try all again leaves out feeds that were removed or came back meanwhile", async () => {
  const all = library(stopped("a"), stopped("b"), stopped("c"), stopped("d"));
  const waiting = answering(all);
  const { api, user } = await all.show();
  await shown(4);
  await user.click(retryAll());
  await asked(waiting, "a");
  await user.click(button("b", "Remove"));
  all.wake("c");
  await announce(api);
  await waiting[0]!.fails();
  await asked(waiting, "a", "d");
  await user.click(there().getByRole("button", { name: "Remove all" }));
  await waitFor(() => expect(section()).toBeNull());
  await waiting[1]!.fails();
  expect(waiting).toHaveLength(2);
  expect(document.body).not.toHaveTextContent("could not be removed");
});

/** Answers each try with the code of its feed, and those without one work again. */
async function roundOf(codes: (ErrorCode | null)[]) {
  const all = library(...many(codes.length));
  all.changes.retryFeed.mockImplementation(async (id) => {
    const code = codes[Number(id.slice(1))];
    if (!code) return all.wake(id);
    all.find(id).lastError = code;
    throw code;
  });
  const { user } = await all.show();
  await shown(Math.min(codes.length, 5));
  await user.click(retryAll());
}

test.each<[string, (ErrorCode | null)[], string]>([
  ["all sites want a pause", ["refused", "refused", "refused"],
    "Some sites want no requests from feedstone right now. Try again later."],
  ["one site wants a pause", ["server", "refused"],
    "None of them works again yet. Some sites want no requests from feedstone right now. Try again later."],
  ["all wait for a decision", ["other_feed", "other_feed"],
    "2 feeds answer again, but may belong to somebody else now. You decide whether to follow them."],
  ["one works and one waits for a decision", [null, "other_feed", "server"],
    "1 feed works again. 1 feed answers again, but may belong to somebody else now. You decide whether to follow it."],
  ["one works and the others cannot be reached", ["network", null, "network"], "1 feed works again."],
  ["the disk is full at once", ["storage", "server"],
    "Stopped after 1 of 2 feeds. This could not be saved on this computer. Check that there is free disk space, then try again."],
  ["the disk is full after one that works", [null, "storage", "server"],
    "Stopped after 2 of 3 feeds. 1 feed works again. This could not be saved on this computer. Check that there is free disk space, then try again."],
])("Try all again, when %s, says only what is true", async (_, codes, text) => {
  await roundOf(codes);
  expect(await screen.findByText(text)).toBeVisible();
});

test("after a round in which a feed came back, the rest of the window is loaded once", async () => {
  const all = library(...many(3));
  const waiting = answering(all);
  const { user } = await all.show();
  await shown(3);
  await waitFor(() => expect(all.changes.unread).toHaveBeenCalled());
  const before = all.changes.unread.mock.calls.length;
  await user.click(retryAll());
  await asked(waiting, "n0");
  await waiting[0]!.works();
  await asked(waiting, "n0", "n1");
  await waiting[1]!.works();
  await asked(waiting, "n0", "n1", "n2");
  expect(all.changes.unread).toHaveBeenCalledTimes(before);
  await waiting[2]!.fails();
  await screen.findByText("2 feeds work again.");
  await waitFor(() => expect(all.changes.unread).toHaveBeenCalledTimes(before + 1));
});

test("the end of a round leaves the Undo of a removed feed where it is", async () => {
  const all = library(...many(3));
  const waiting = answering(all);
  const { user } = await all.show();
  await shown(3);
  await user.click(retryAll());
  await asked(waiting, "n0");
  await user.click(button("n1", "Remove"));
  await screen.findByRole("button", { name: "Undo" });
  await waiting[0]!.fails();
  await asked(waiting, "n0", "n2");
  await waiting[1]!.fails();
  await screen.findByText("None of them works again yet.");
  // One that is leaving is marked a moment later, and is still drawn here.
  await act(() => new Promise((resolve) => setTimeout(resolve, 300)));
  const undo = screen.getByRole("button", { name: "Undo" });
  expect(undo.closest("[data-sonner-toast]")).toHaveAttribute("data-removed", "false");
  await user.click(undo);
  await shown(3);
});

test("each row has the icon of its feed, which is not heard", async () => {
  await library({ ...stopped("a"), icon: "a".repeat(64) }, stopped("b")).show();
  const list = await screen.findByRole("list", { name: i18n.t("feeds.stopped.title") });
  const [first, second] = within(list).getAllByRole("listitem");
  expect(first!.querySelector("img[data-icon]")).toHaveAttribute("alt", "");
  expect(second!.querySelector("[data-icon]")).toHaveAttribute("data-letter", "F");
  expect(second!.querySelector("[data-icon]")).toHaveAttribute("aria-hidden", "true");
});
