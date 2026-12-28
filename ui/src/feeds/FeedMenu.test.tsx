import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api, FeedInfo, Interval } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { feed, later, setUpBrowser, setWide } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { feedRow, languages, options, showFeeds } from "./testing";

setUpBrowser();

const { menu, rename } = en.feeds;

async function openMenu(title: string, ...args: Parameters<typeof showFeeds>) {
  const shown = await showFeeds(...args);
  const trigger = await options(title);
  await shown.user.click(trigger);
  return { ...shown, row: trigger.closest("[role=treeitem]") };
}

const item = (name: string) => screen.getByRole("menuitem", { name });
const check = (name: string) => screen.getByRole("menuitemcheckbox", { name });
const stored = async (api: { feeds(): Promise<FeedInfo[]> }, id: string) =>
  (await api.feeds()).find((other) => other.id === id);

describe("the name", () => {
  test("is asked for in a dialog, and shows at once", async () => {
    const answer = later<void>();
    const renameFeed = vi.fn(() => answer.promise);
    const { user, row } = await openMenu("Query Plan", { renameFeed });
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
    await waitFor(() => expect(row).toHaveFocus());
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
    const { user, row } = await openMenu("Query Plan", { renameFeed });
    await user.click(item(menu.rename));
    await screen.findByRole("dialog");
    await user.keyboard("Other{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await feedRow("Query Plan")).toBeVisible();
    expect(renameFeed).not.toHaveBeenCalled();
    await waitFor(() => expect(row).toHaveFocus());
  });
});

describe("Mark all as done", () => {
  test("says how many, and Undo brings them back", async () => {
    const { api, user } = await openMenu("Query Plan");
    const before = (await api.articlesIn({ type: "feed", id: "query" }, null)).items.length;
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText(`${before} articles marked as done`)).toBeVisible();
    expect((await api.articlesIn({ type: "feed", id: "query" }, null)).items).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(async () =>
      expect((await api.articlesIn({ type: "feed", id: "query" }, null)).items).toHaveLength(before),
    );
  });

  test("has nothing to undo when there was nothing", async () => {
    const { user } = await openMenu("Query Plan", { doneAll: async () => ({ at: "now", count: 0 }) });
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText(en.home.all_done_none)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  test("is the same in Home, and the number is written as in the language", async () => {
    const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "now", count: 1234 }));
    const { user, api } = await openMenu("Query Plan", { doneAll, onArticlesChanged: () => () => {} });
    const home = vi.spyOn(api, "home");
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText("1,234 articles marked as done")).toBeVisible();
    expect(home).toHaveBeenCalled();
  });

  test("does not wait for another feed, but runs once for each", async () => {
    const doneAll = vi.fn<Api["doneAll"]>(() => new Promise(() => {}));
    const { user } = await openMenu("Query Plan", { doneAll });
    await user.click(item(en.commands.names.done_all));
    for (const title of ["Desk Software", "Query Plan"]) {
      await user.click(await options(title));
      await user.click(item(en.commands.names.done_all));
    }
    expect(doneAll.mock.calls.map(([list]) => list.id)).toEqual(["query", "desk"]);
  });

  test("takes the place of an older message, also when there was nothing", async () => {
    const doneAll = vi.fn<Api["doneAll"]>(async () => ({ at: "now", count: 0 })).mockRejectedValueOnce("storage");
    const { user } = await openMenu("Query Plan", { doneAll });
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
    await user.click(await options("Query Plan"));
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText(en.home.all_done_none)).toBeVisible();
    // It would go away by itself after some seconds.
    await waitFor(() => expect(screen.queryByText(en.home.not_stored)).toBeNull(), { timeout: 1000 });
  });

  test("says when it failed", async () => {
    const { user } = await openMenu("Query Plan", { doneAll: () => Promise.reject("storage") });
    await user.click(item(en.commands.names.done_all));
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  });
});

test("the full page can always be loaded, unless the feed does not allow it", async () => {
  const { api, user } = await openMenu("Query Plan");
  expect(check(menu.full_page)).not.toBeChecked();
  await user.click(check(menu.full_page));
  await waitFor(async () => expect(await stored(api, "query")).toMatchObject({ fullPage: true }));
  await user.click(await options("Query Plan"));
  expect(check(menu.full_page)).toBeChecked();
  await user.keyboard("{Escape}");
  await user.click(await options("Cuaderno de Código"));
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
  await user.click(await options("Lowlevel Notes"));
  await openChoices();
  await user.keyboard("{Home}{Enter}");
  await waitFor(async () => expect(await stored(api, "lowlevel")).toMatchObject({ interval: null }));
});

test("a choice that is not stored goes back, with a message", async () => {
  const no = () => Promise.reject("storage");
  const { user } = await openMenu("Query Plan", { setFeedPrivate: no, renameFeed: no });
  await user.click(check(menu.private));
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  await user.click(await options("Query Plan"));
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

test.each(languages)("in %s, every action has its text", async (language, texts) => {
  await i18n.changeLanguage(language);
  const { user } = await openMenu("Query Plan");
  for (const name of [texts.feeds.menu.rename, texts.commands.names.done_all, texts.feeds.menu.interval]) {
    expect(item(name)).toBeVisible();
  }
  for (const name of [texts.feeds.menu.full_page, texts.feeds.menu.private]) expect(check(name)).toBeVisible();
  await user.click(item(texts.feeds.menu.interval));
  expect(await screen.findByRole("menuitemradio", { name: texts.settings.interval.h12 })).toBeVisible();
});

describe("the choices for how often say what is in use", () => {
  async function names(changes: Partial<FeedInfo>, interval: Interval, language: "en" | "es" | "pt" = "en") {
    setWide(false);
    const base = { ...createSampleApi(), folders: async () => [], feeds: async () => [feed({ id: "a", title: "A feed", ...changes })] };
    await base.saveSettings({ ...(await base.settings()), interval, language });
    await i18n.changeLanguage(language);
    render(<ApiContext value={base}><App /></ApiContext>);
    await userEvent.click(await screen.findByRole("button", { name: i18n.t("home.views.feeds") }));
    await userEvent.click(await options("A feed"));
    await userEvent.click(item(i18n.t("feeds.menu.interval")));
    return (await screen.findAllByRole("menuitemradio")).slice(0, 2).map(({ textContent }) => textContent);
  }

  test("a fixed one of the app", async () => {
    expect(await names({ checkedEvery: 180 }, "h3")).toEqual(["As in the app (every 3 hours)", "Automatic"]);
  });

  test.each([
    ["en", 30, "As in the app (automatic, now every 30 minutes)"],
    ["en", 47, "As in the app (automatic, now every 47 minutes)"],
    ["en", 60, "As in the app (automatic, now every hour)"],
    ["en", 100, "As in the app (automatic, now every 1.5 hours)"],
    ["es", 30, "Como en la app (automático, ahora cada 30 minutos)"],
    ["es", 100, "Como en la app (automático, ahora cada 1,5 horas)"],
    ["pt", 30, "Como no app (automático, agora a cada 30 minutos)"],
    ["pt", 300, "Como no app (automático, agora a cada 5 horas)"],
  ] as const)("in %s, automatic with %s minutes", async (language, checkedEvery, text) => {
    expect((await names({ checkedEvery }, "automatic", language))[0]).toBe(text);
  });

  test("automatic for this feed only", async () => {
    expect(await names({ interval: "automatic", checkedEvery: 30 }, "h3"))
      .toEqual(["As in the app (every 3 hours)", "Automatic, now every 30 minutes"]);
  });

  test("the minutes of a fixed one are not those of automatic", async () => {
    expect(await names({ interval: "h12", checkedEvery: 720 }, "automatic")).toEqual(["As in the app (automatic)", "Automatic"]);
  });
});
