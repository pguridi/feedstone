import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { FeedInfo } from "../api";
import { feed, later, setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";
import { feedRow, showFeeds } from "./testing";

setUpBrowser();

const { menu, rename } = en.feeds;

async function openMenu(title: string, ...args: Parameters<typeof showFeeds>) {
  const shown = await showFeeds(...args);
  const trigger = await screen.findByRole("button", { name: i18n.t("feeds.menu.open", { title }) });
  await shown.user.click(trigger);
  return { ...shown, trigger };
}

const item = (name: string) => screen.getByRole("menuitem", { name });
const check = (name: string) => screen.getByRole("menuitemcheckbox", { name });
const stored = async (api: { feeds(): Promise<FeedInfo[]> }, id: string) =>
  (await api.feeds()).find((other) => other.id === id);

describe("the name", () => {
  test("is asked for in a dialog, and shows at once", async () => {
    const answer = later<void>();
    const renameFeed = vi.fn(() => answer.promise);
    const { user, trigger } = await openMenu("Query Plan", { renameFeed });
    await user.click(item(menu.rename));
    const dialog = within(await screen.findByRole("dialog", { name: rename.title }));
    const field = dialog.getByRole("textbox", { name: rename.name });
    expect(field).toHaveValue("Query Plan");
    expect(field).toHaveFocus();
    // The old name is selected, so typing replaces it.
    await user.keyboard("  Plans {Enter}");
    expect(renameFeed).toHaveBeenCalledExactlyOnceWith("query", "Plans");
    expect(await feedRow("Plans")).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(trigger).toHaveFocus();
    await act(async () => answer.resolve());
  });

  test("goes back to the feed's own when it is left empty, and says which that is", async () => {
    const { api, user } = await openMenu("El Faro Técnico");
    await user.click(item(menu.rename));
    const field = await screen.findByRole("textbox", { name: rename.name });
    expect(field).toHaveAccessibleDescription(/Its own name is Faro\./);
    await user.clear(field);
    await user.keyboard("{Enter}");
    expect(await feedRow("Faro")).toBeVisible();
    expect(await stored(api, "faro")).toMatchObject({ title: "Faro", named: false });
  });

  test("goes back with a button too", async () => {
    const { api, user } = await openMenu("El Faro Técnico");
    await user.click(item(menu.rename));
    await user.click(await screen.findByRole("button", { name: rename.use_own }));
    expect(await feedRow("Faro")).toBeVisible();
    expect(await stored(api, "faro")).toMatchObject({ named: false });
  });

  test("offers no way back when nobody gave it a name", async () => {
    const renameFeed = vi.fn(async () => {});
    const { user } = await openMenu("Query Plan", { renameFeed });
    await user.click(item(menu.rename));
    const field = await screen.findByRole("textbox", { name: rename.name });
    expect(screen.queryByRole("button", { name: rename.use_own })).toBeNull();
    expect(screen.queryByText(/Its own name/)).toBeNull();
    // Nothing changes, so nothing is stored.
    await user.clear(field);
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(renameFeed).not.toHaveBeenCalled();
  });

  test("stays when the dialog is cancelled", async () => {
    const renameFeed = vi.fn(async () => {});
    const { user, trigger } = await openMenu("Query Plan", { renameFeed });
    await user.click(item(menu.rename));
    await screen.findByRole("dialog");
    await user.keyboard("Other{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await feedRow("Query Plan")).toBeVisible();
    expect(renameFeed).not.toHaveBeenCalled();
    expect(trigger).toHaveFocus();
  });
});

describe("Mark all as done", () => {
  test("says how many, and Undo brings them back", async () => {
    const { api, user } = await openMenu("Query Plan");
    const before = (await api.articlesIn({ type: "feed", id: "query" }, null)).items.length;
    await user.click(item(menu.done_all));
    expect(await screen.findByText(`${before} articles marked as done`)).toBeVisible();
    expect((await api.articlesIn({ type: "feed", id: "query" }, null)).items).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(async () =>
      expect((await api.articlesIn({ type: "feed", id: "query" }, null)).items).toHaveLength(before),
    );
  });

  test("has nothing to undo when there was nothing", async () => {
    const { user } = await openMenu("Query Plan", { doneAll: async () => ({ at: "now", count: 0 }) });
    await user.click(item(menu.done_all));
    expect(await screen.findByText(en.feeds.done_all_none)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  test("says when it failed", async () => {
    const { user } = await openMenu("Query Plan", { doneAll: () => Promise.reject("storage") });
    await user.click(item(menu.done_all));
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  });
});

test("the full page can always be loaded, unless the feed does not allow it", async () => {
  const { api, user } = await openMenu("Query Plan");
  expect(check(menu.full_page)).not.toBeChecked();
  await user.click(check(menu.full_page));
  await waitFor(async () => expect(await stored(api, "query")).toMatchObject({ fullPage: true }));
  await user.click(screen.getByRole("button", { name: "Options for Query Plan" }));
  expect(check(menu.full_page)).toBeChecked();
  await user.keyboard("{Escape}");
  await user.click(screen.getByRole("button", { name: "Options for Cuaderno de Código" }));
  expect(check(menu.private)).toBeVisible();
  expect(screen.queryByRole("menuitemcheckbox", { name: menu.full_page })).toBeNull();
});

test("a feed can be private, with what that does", async () => {
  const { api, user } = await openMenu("Oficina Digital");
  expect(check(menu.private)).toBeChecked();
  expect(check(menu.private)).toHaveAccessibleDescription(menu.private_text);
  await user.click(check(menu.private));
  await waitFor(async () => expect(await stored(api, "oficina")).toMatchObject({ private: false }));
});

test("a feed has its own interval, or that of the app", async () => {
  const { api, user } = await openMenu("Lowlevel Notes");
  // With the keys: jsdom leaves the menu open after a click inside a submenu.
  const openChoices = async () => {
    act(() => item(menu.interval).focus());
    await user.keyboard("{ArrowRight}");
    await screen.findAllByRole("menuitemradio");
  };
  await openChoices();
  const names = screen.getAllByRole("menuitemradio").map(({ textContent }) => textContent);
  expect(names).toEqual([
    "As in the app", "Automatic", "Every 15 minutes", "Every 30 minutes", "Every hour", "Every 3 hours",
    "Every 12 hours", "Every 24 hours",
  ]);
  expect(screen.getByRole("menuitemradio", { checked: true })).toHaveTextContent("Every 3 hours");
  await user.keyboard("{Home}{ArrowDown}{ArrowDown}{Enter}");
  expect(await feedRow("Lowlevel Notes")).toHaveTextContent("Every 15 minutes");
  expect(await stored(api, "lowlevel")).toMatchObject({ interval: "m15" });
  await user.click(screen.getByRole("button", { name: "Options for Lowlevel Notes" }));
  await openChoices();
  await user.keyboard("{Home}{Enter}");
  await waitFor(async () => expect(await stored(api, "lowlevel")).toMatchObject({ interval: null }));
});

test("a choice that is not stored goes back, with a message", async () => {
  const no = () => Promise.reject("storage");
  const { user } = await openMenu("Query Plan", { setFeedPrivate: no, renameFeed: no });
  await user.click(check(menu.private));
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Options for Query Plan" }));
  expect(check(menu.private)).not.toBeChecked();
  await user.click(item(menu.rename));
  await screen.findByRole("dialog");
  await user.keyboard("Plans{Enter}");
  expect(await feedRow("Query Plan")).toBeVisible();
});

test("the keys of the list do nothing while the menu or the dialog is open", async () => {
  const { api, user } = await openMenu("Query Plan");
  const before = (await api.home(null)).priority.length;
  await user.keyboard("e");
  await user.click(item(menu.rename));
  await screen.findByRole("dialog");
  await user.keyboard("jez");
  expect((await api.home(null)).priority).toHaveLength(before);
});

test("hostile names are ordinary text in the menu and in the dialog", async () => {
  const title = "<img src=x onerror=alert(1)>";
  const ownTitle = "$t(home.title) {{count}} <b>x</b>";
  const { user } = await openMenu(title, { feeds: async () => [feed({ title, ownTitle, named: true })] });
  await user.click(item(menu.rename));
  const field = await screen.findByRole("textbox", { name: rename.name });
  expect(field).toHaveValue(title);
  expect(field.getAttribute("aria-describedby")).toBeTruthy();
  expect(screen.getByRole("dialog")).toHaveTextContent(ownTitle);
  expect(document.querySelector("[role=dialog] img, [role=dialog] b")).toBeNull();
});

test.each([["en", en], ["es", es], ["pt", pt]] as const)("in %s, every action has its text", async (language, texts) => {
  await i18n.changeLanguage(language);
  const { user } = await openMenu("Query Plan");
  for (const name of [texts.feeds.menu.rename, texts.feeds.menu.done_all, texts.feeds.menu.interval]) {
    expect(item(name)).toBeVisible();
  }
  for (const name of [texts.feeds.menu.full_page, texts.feeds.menu.private]) expect(check(name)).toBeVisible();
  await user.click(item(texts.feeds.menu.interval));
  expect(await screen.findByRole("menuitemradio", { name: texts.settings.interval.h12 })).toBeVisible();
});
