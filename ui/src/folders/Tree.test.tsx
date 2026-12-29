import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Api, ErrorCode, TreeNode } from "../api";
import { createSampleApi } from "../api/sample";
import { sampleFeed } from "../api/sample-articles";
import { languages } from "../feeds/testing";
import {
  announce, card, goFeeds, goHome, home, later, openMenu, opened, openReader, resize, selectedRow,
  setUpBrowser, setWide, showMain, title, withoutFeeds,
} from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import {
  choose, focused, focusOn, item, manyFeeds, named, nameOf, optionsOf, outline, row, rows, show, sidebar, toggle, tree,
} from "./testing";

setUpBrowser();

const all = [
  "Programming", "-Query Plan", "-Lowlevel Notes", "-En español", "--Cuaderno de Código", "--El Faro Técnico",
  "Databases", "-Query Plan", "Desk Software", "Café com Bytes", "Oficina Digital", "دفتر البرمجة",
  "Old Tree", "Paper Boats", "El Molino",
];

describe("the places", () => {
  test("the tree stands between Discover and Feeds, and the menu of commands comes last", async () => {
    await show();
    const nav = screen.getByRole("navigation");
    const parts = [...nav.querySelectorAll("button, [role=tree]")].filter((part) => !part.closest("[role=tree] *"));
    expect(parts.map((part) => part.getAttribute("aria-label") ?? part.getAttribute("title"))).toEqual([
      "Home", "Saved", "Search", "Discover", "Folders and feeds", "Feeds", "Settings", "Commands",
    ]);
  });

  test("with 500 feeds only the tree scrolls, and only what can be seen is drawn", async () => {
    await show(manyFeeds(500));
    await resize({ window: 600, row: 28 });
    expect(rows().length).toBeLessThan(50);
    expect(rows()[0]).toHaveAttribute("aria-setsize", "500");
    const scroller = tree().parentElement!;
    expect(scroller).toHaveClass("overflow-auto", "flex-1");
    for (const name of ["Home", "Saved", "Search", "Feeds", "Settings", /^Commands/]) {
      const button = sidebar().getByRole("button", { name });
      expect(scroller).not.toContainElement(button);
      expect(button).toHaveClass("shrink-0");
    }
  });

  test("below 1000 pixels the sidebar has no tree, and the Feeds screen has it", async () => {
    const { user } = await show();
    setWide(false);
    expect(screen.queryByRole("tree")).toBeNull();
    await user.click(goFeeds());
    const main = within(await screen.findByRole("tree", { name: "Your feeds" }));
    expect(main.getAllByRole("treeitem").map(nameOf)).toEqual(all.map((name) => name.replaceAll("-", "")));
    expect(main.getByText("lowlevel.example")).toBeVisible();
    setWide(true);
    expect(tree()).toBeInTheDocument();
  });

  test("without feeds there is no tree", async () => {
    showMain({}, "one_list", await withoutFeeds());
    expect(await screen.findByText(en.starter.title)).toBeVisible();
    expect(screen.queryByRole("tree")).toBeNull();
  });

  test("when the folders cannot be loaded, the feeds are there without them", async () => {
    await show({ folders: () => Promise.reject("storage") });
    expect(outline()).toHaveLength(11);
  });

  test("the progress of checks stands above Home, also when it is empty, and on the Feeds screen", async () => {
    const { user } = showMain({
      unread: async () => ({ feeds: {}, folders: {}, unchecked: 3 }), home: async () => home({ rest: [] }),
    });
    expect(await screen.findByText("0 of 3 feeds checked")).toBeVisible();
    expect(await screen.findByText(en.home.empty.no_articles.title)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Saved" }));
    expect(screen.queryByText("0 of 3 feeds checked")).toBeNull();
    await user.click(goFeeds());
    expect(await screen.findByText("0 of 3 feeds checked")).toBeVisible();
  });
});

describe("the rows", () => {
  test("are nested, in the order of the store", async () => {
    await show();
    expect(outline()).toEqual(all);
    const [inner] = await named("En español");
    expect(inner).toHaveAttribute("aria-posinset", "3");
    expect(inner).toHaveAttribute("aria-setsize", "3");
  });

  test("a click opens the list, and marks a feed in both of its folders", async () => {
    const { user } = await show();
    await user.click((await named("Query Plan"))[1]!);
    await waitFor(() => expect(title()).toHaveTextContent("Query Plan"));
    const marked = rows().filter((row) => row.getAttribute("aria-current") === "page");
    expect(marked.map(nameOf)).toEqual(["Query Plan", "Query Plan"]);
    expect(sidebar().getByRole("button", { name: "Home" })).not.toHaveAttribute("aria-current");
    await waitFor(() => expect(selectedRow()).toHaveFocus());
    await user.click(goHome());
    expect(tree().querySelector("[aria-current]")).toBeNull();
  });

  test("the row of a list that was opened elsewhere comes into view", async () => {
    const articlesIn = async () => ({ items: [card("x")], next: null, moment: null });
    const { user } = await show({ ...manyFeeds(500), articlesIn });
    await user.click(goFeeds());
    const main = within(await screen.findByRole("tree", { name: "Your feeds" }));
    const seen = vi.spyOn(Element.prototype, "scrollIntoView");
    act(() => main.getAllByRole("treeitem")[0]!.focus());
    await user.keyboard("{End}");
    expect(focused()).toBe("Feed number 499");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(title()).toHaveTextContent("Feed number 499"));
    const marked = tree().querySelector("[aria-current=page]")!;
    expect(nameOf(marked)).toBe("Feed number 499");
    expect(seen.mock.contexts.at(-1)).toBe(marked);
  });

  test("a folder closes and opens, the same in both places", async () => {
    const { user } = await show();
    const folder = await row("Programming");
    expect(folder).toHaveAttribute("aria-expanded", "true");
    await user.click(toggle(folder));
    expect(folder).toHaveAttribute("aria-expanded", "false");
    expect(outline()).toEqual(["Programming", ...all.slice(6)]);
    // The arrow does not open the list.
    expect(title()).toHaveTextContent("Home");
    await user.click(goFeeds());
    const main = within(await screen.findByRole("tree", { name: "Your feeds" }));
    const same = main.getAllByRole("treeitem")[0]!;
    expect(same).toHaveAttribute("aria-expanded", "false");
    await user.click(toggle(same));
    expect(outline()).toEqual(all);
    expect(await row("Desk Software")).not.toHaveAttribute("aria-expanded");
  });

  test("names from outside are ordinary text, and a folder without one says so", async () => {
    const hostile = "<img src=x onerror=alert(1)> $t(home.title) {{count}}";
    await show({ folders: async () => [
      { type: "folder", id: "a", name: hostile, children: [] }, { type: "folder", id: "b", name: "  ", children: [] },
    ] });
    expect(outline().slice(0, 2)).toEqual([hostile, "Untitled"]);
    expect(document.querySelector("nav img:not([data-icon])")).toBeNull();
    expect((await row(hostile)).querySelector("[dir=auto] .truncate")).toHaveTextContent("<img");
  });

  test("the indent stops growing after the sixth level", async () => {
    const nest = (level: number): TreeNode[] =>
      level > 9 ? [] : [{ type: "folder", id: `l${level}`, name: `Level ${level}`, children: nest(level + 1) }];
    await show({ folders: async () => nest(1) });
    const indents = rows().slice(0, 9).map((row) => parseInt(row.style.paddingInlineStart));
    expect(new Set(indents.slice(0, 6)).size).toBe(6);
    expect(new Set(indents.slice(5)).size).toBe(1);
    // From there on a number says how deep it is.
    expect(rows().slice(0, 9).map((row) => row.querySelector("[data-level]")?.textContent)).toEqual([
      undefined, undefined, undefined, undefined, undefined, "6", "7", "8", "9",
    ]);
  });

  test("an empty folder says so", async () => {
    await show({ folders: async () => [
      { type: "folder", id: "a", name: "Nothing", children: [] },
      { type: "folder", id: "b", name: "Something", children: [{ type: "feed", id: "p", feedId: "desk" }] },
    ], unread: async () => ({ feeds: {}, folders: { b: 2 }, unchecked: 0 }) });
    expect(await row("Nothing")).toHaveAccessibleName("Nothing Empty");
    expect(await row("Something")).toHaveAccessibleName("Something 2 unread");
  });

  test("a stopped feed has a mark in the place of its number, and still opens", async () => {
    const { user } = await show({ unread: async () => ({ feeds: { old_tree: 4, desk: 2 }, folders: {}, unchecked: 0 }) });
    const stopped = await row("Old Tree");
    expect(stopped).toHaveAccessibleName("Old Tree stopped working");
    expect(stopped).not.toHaveTextContent("4");
    expect(stopped.querySelector("svg.lucide-triangle-alert")).not.toBeNull();
    expect(await row("Desk Software")).toHaveAccessibleName("Desk Software 2 unread");
    await user.click(stopped);
    expect(title()).toHaveTextContent("Old Tree");
  });

  test("show how much is unread, but not 0, and at most 999+", async () => {
    await show({ unread: async () => ({ feeds: { desk: 1000, lowlevel: 999, cafe: 0 }, folders: { code: 7 }, unchecked: 0 }) });
    await waitFor(async () => expect(await row("Desk Software")).toHaveTextContent("999+"));
    expect(await row("Desk Software")).toHaveAccessibleName("Desk Software 1,000 unread");
    expect(await row("Lowlevel Notes")).toHaveTextContent(/999(?!\+)/);
    expect(await row("Café com Bytes")).toHaveAccessibleName("Café com Bytes");
    expect(await row("Programming")).toHaveAccessibleName("Programming 7 unread");
  });

  test("reading an article does not render the rows whose number stays", async () => {
    const feeds = [sampleFeed("a", "Feed A"), sampleFeed("b", "Feed B")];
    const { user } = await show({
      feeds: async () => feeds, folders: async () => [], setDone: async () => {},
      unread: async () => ({ feeds: { a: 3, b: 5 }, folders: {}, unchecked: 0 }),
      home: async () => home({ rest: [card("x", { feeds: ["a"] })] }),
    });
    await waitFor(async () => expect(await row("Feed A")).toHaveTextContent("3"));
    const texts = vi.spyOn(i18n.services.interpolator, "interpolate");
    await user.keyboard("e");
    await waitFor(async () => expect(await row("Feed A")).toHaveTextContent("2"));
    const asked = texts.mock.calls.map(([, data]) => (data as { title?: string }).title);
    expect(asked).toContain("Feed A");
    expect(asked).not.toContain("Feed B");
  });
});

describe("the keys", () => {
  test("Tab stops once, at the row where it was before", async () => {
    const { user } = await show();
    act(() => sidebar().getByRole("button", { name: "Discover" }).focus());
    await user.tab();
    expect(focused()).toBe("Programming");
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(focused()).toBe("Lowlevel Notes");
    await user.tab();
    expect(sidebar().getByRole("button", { name: "Feeds" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(focused()).toBe("Lowlevel Notes");
    expect(tree().querySelectorAll("[tabindex='0'], button:not([tabindex='-1'])")).toHaveLength(1);
  });

  test("the arrows move between the rows, and open and close folders", async () => {
    const { user } = await show();
    await focusOn("Programming");
    await user.keyboard("{ArrowUp}");
    expect(focused()).toBe("Programming");
    await user.keyboard("{ArrowLeft}");
    expect(outline()).toHaveLength(10);
    await user.keyboard("{ArrowDown}");
    expect(focused()).toBe("Databases");
    await user.keyboard("{ArrowUp}{ArrowRight}");
    expect(outline()).toEqual(all);
    expect(focused()).toBe("Programming");
    // An open one leads inside, and Left leads out again.
    await user.keyboard("{ArrowRight}");
    expect(focused()).toBe("Query Plan");
    await user.keyboard("{ArrowRight}");
    expect(focused()).toBe("Query Plan");
    await user.keyboard("{ArrowLeft}");
    expect(focused()).toBe("Programming");
    await user.keyboard("{End}{ArrowDown}");
    expect(focused()).toBe("El Molino");
    await user.keyboard("{Home}");
    expect(focused()).toBe("Programming");
  });

  test("Enter opens the list of the row and not the selected article", async () => {
    const { user } = await show();
    const row = await focusOn("Databases");
    fireEvent.keyDown(row, { key: "Enter", repeat: true });
    expect(title()).toHaveTextContent("Home");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(title()).toHaveTextContent("Databases"));
    expect(opened()).toBeNull();
  });

  test("Option with an arrow moves the row among its neighbours, and the focus goes with it", async () => {
    const moveNode = vi.fn<Api["moveNode"]>();
    const base = createSampleApi();
    moveNode.mockImplementation(base.moveNode);
    const { user } = await show({ moveNode }, "one_list", base);
    await focusOn("Lowlevel Notes");
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(outline().slice(0, 3)).toEqual(["Programming", "-Lowlevel Notes", "-Query Plan"]);
    expect(focused()).toBe("Lowlevel Notes");
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(moveNode).toHaveBeenCalledExactlyOnceWith("lowlevel", "code", "query");
    await user.keyboard("{Alt>}{ArrowDown}{ArrowDown}{ArrowDown}{/Alt}");
    expect(outline().slice(0, 6)).toEqual(["Programming", "-Query Plan", "-En español", "--Cuaderno de Código", "--El Faro Técnico", "-Lowlevel Notes"]);
    expect(focused()).toBe("Lowlevel Notes");
    await waitFor(async () => expect((await base.folders())[0]).toMatchObject({ children: [{ id: "query" }, { id: "spanish" }, { id: "lowlevel" }] }));
  });

  test("many moves in a row load everything again only once", async () => {
    const base = createSampleApi(undefined, { isSilent: true });
    const moveNode = vi.fn(base.moveNode);
    const folders = vi.fn(base.folders);
    const { user } = await show({ moveNode, folders }, "one_list", base);
    await focusOn("Databases");
    folders.mockClear();
    const answer = later<void>();
    moveNode.mockReturnValueOnce(answer.promise);
    await user.keyboard("{Alt>}{ArrowDown}{ArrowDown}{ArrowDown}{/Alt}");
    await act(async () => answer.resolve());
    await waitFor(() => expect(moveNode).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(folders).toHaveBeenCalled());
    expect(folders).toHaveBeenCalledOnce();
  });

  test("J goes on to the articles, but E, S and O do nothing to them from here", async () => {
    const base = createSampleApi();
    const [setDone, setSaved, openOriginal] = [vi.fn(base.setDone), vi.fn(base.setSaved), vi.fn(base.openOriginal)];
    const { user } = await show({ setDone, setSaved, openOriginal }, "one_list", base);
    await focusOn("Databases");
    await user.keyboard("eso");
    for (const act of [setDone, setSaved, openOriginal]) expect(act).not.toHaveBeenCalled();
    await user.keyboard("j");
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("e");
    expect(setDone).toHaveBeenCalledOnce();
  });

  test("Space opens the list as Enter does", async () => {
    const { user } = await show();
    await focusOn("Databases");
    await user.keyboard(" ");
    await waitFor(() => expect(title()).toHaveTextContent("Databases"));
  });

  test("a key for a button in the row, or for an open menu, is not for the tree", async () => {
    const moveNode = vi.fn(async () => {});
    const { user } = await show({ moveNode });
    await user.click(goFeeds());
    const star = await screen.findByRole("button", { name: "Mark Desk Software as important" });
    act(() => star.focus());
    await user.keyboard("{Enter}");
    expect(star).toHaveAccessibleName(/^Unmark/);
    await user.keyboard(" ");
    expect(star).toHaveAccessibleName(/^Mark/);
    expect(title()).toHaveTextContent("Feeds");
    await focusOn("Databases");
    await user.keyboard("{Shift>}{F10}{/Shift}");
    await screen.findByRole("menu");
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(moveNode).not.toHaveBeenCalled();
  });

  test.each(["{ContextMenu}", "{Shift>}{F10}{/Shift}"])("%s opens the menu of the row, and Escape gives the focus back", async (keys) => {
    const { user } = await show();
    const target = await focusOn("Databases");
    await user.keyboard(keys);
    expect(await screen.findByRole("menu")).toBeVisible();
    // The keys of the menu do not move the tree.
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(document.activeElement).toHaveAttribute("role", "menuitem");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(target).toHaveFocus());
    expect(title()).toHaveTextContent("Home");
  });

  test("the menu moves a row too, but not past the ends", async () => {
    const { user } = await show();
    await user.click(optionsOf(await row("Programming")));
    expect(item("Move up")).toHaveAttribute("aria-disabled", "true");
    await user.click(item("Move down"));
    expect(outline()[0]).toBe("Databases");
    await waitFor(() => expect(focused()).toBe("Programming"));
  });

  test("the menu of commands gives the focus back to the row", async () => {
    const { user } = await show();
    const target = await focusOn("Databases");
    await user.keyboard(openMenu);
    await screen.findByRole("dialog");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(target).toHaveFocus());
  });
});

describe("changes", () => {
  const field = () => screen.findByRole("textbox", { name: "Name" });

  test("a folder is renamed in a dialog, but not to nothing", async () => {
    const answer = later<void>();
    const renameFolder = vi.fn(() => answer.promise);
    const { user } = await show({ renameFolder });
    await choose(user, "Databases", "Rename…");
    expect(await field()).toHaveValue("Databases");
    await user.clear(await field());
    await user.keyboard("  {Enter}");
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    expect(renameFolder).not.toHaveBeenCalled();
    await user.keyboard("Storage {Enter}");
    expect(renameFolder).toHaveBeenCalledExactlyOnceWith("databases", "Storage");
    expect(outline()).toContain("Storage");
    await waitFor(() => expect(focused()).toBe("Storage"));
    await act(async () => answer.reject("storage" satisfies ErrorCode));
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
    expect(outline()).toEqual(all);
  });

  test("a new folder inside another one shows, also when that was closed", async () => {
    const { api, user } = await show();
    await focusOn("Databases");
    await user.keyboard("{ArrowLeft}");
    await choose(user, "Databases", "New folder inside…");
    await user.type(await field(), "SQLite{Enter}");
    expect(outline().slice(6, 9)).toEqual(["Databases", "-Query Plan", "-SQLite"]);
    await waitFor(() => expect(focused()).toBe("SQLite"));
    expect((await api.folders())[1]).toMatchObject({ children: [{}, { name: "SQLite" }] });
  });

  test("the Feeds screen makes one at the top", async () => {
    const { api, user } = await show();
    await user.click(goFeeds());
    const button = await screen.findByRole("button", { name: "New folder" });
    await user.click(button);
    await user.type(await field(), "Later{Enter}");
    // At the top, where it can be seen from the button.
    expect(outline()[0]).toBe("Later");
    await waitFor(async () => expect((await api.folders())[0]).toMatchObject({ name: "Later" }));
    expect(outline()[0]).toBe("Later");
    await waitFor(() => expect(button).toHaveFocus());
  });

  test("a new folder that is not stored goes away, with a message", async () => {
    const { user } = await show({ createFolder: () => Promise.reject("storage") });
    await choose(user, "Databases", "New folder inside…");
    await user.type(await field(), "SQLite{Enter}");
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
    expect(outline()).toEqual(all);
  });

  test("Move to lists the folders with their path, and can be searched", async () => {
    const { user } = await show();
    await choose(user, "Lowlevel Notes", "Move to…");
    const dialog = within(await screen.findByRole("dialog", { name: "Move Lowlevel Notes to" }));
    const names = () => dialog.queryAllByRole("option").map((option) => option.textContent);
    expect(names()).toEqual(["Top level", "Programming / En español", "Databases"]);
    await user.keyboard("espanol");
    expect(names()).toEqual(["Programming / En español"]);
    await user.keyboard("{Enter}");
    expect(outline().slice(0, 6)).toEqual([
      "Programming", "-Query Plan", "-En español", "--Cuaderno de Código", "--El Faro Técnico", "--Lowlevel Notes",
    ]);
    await waitFor(() => expect(focused()).toBe("Lowlevel Notes"));
  });

  test("a message says where it went, and Undo puts it back where it stood", async () => {
    const { api, user } = await show();
    await user.click(toggle(await row("Databases")));
    await choose(user, "Query Plan", "Remove from this folder");
    const before = outline();
    await choose(user, "Lowlevel Notes", "Move to…");
    await user.keyboard("databases{Enter}");
    expect(await screen.findByText("Lowlevel Notes is now in Databases.")).toBeVisible();
    expect(outline()).not.toContain("-Lowlevel Notes");
    // The closed folder has it now.
    await waitFor(() => expect(focused()).toBe("Databases"));
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(outline()).toEqual(before));
    await waitFor(async () => expect((await api.folders())[0]).toMatchObject({ children: [{ id: "lowlevel" }, { id: "spanish" }] }));
    await choose(user, "Lowlevel Notes", "Move to…");
    await user.click(await screen.findByRole("option", { name: "Top level" }));
    expect(await screen.findByText("Lowlevel Notes is now at the top level.")).toBeVisible();
  });

  test("Move to top puts a row before its neighbours", async () => {
    const { api, user } = await show();
    await choose(user, "En español", "Move to top");
    expect(outline().slice(0, 5)).toEqual(["Programming", "-En español", "--Cuaderno de Código", "--El Faro Técnico", "-Query Plan"]);
    await waitFor(() => expect(focused()).toBe("En español"));
    await waitFor(async () => expect((await api.folders())[0]).toMatchObject({ children: [{ id: "spanish" }, {}, {}] }));
    await user.click(optionsOf(await row("En español")));
    expect(item("Move to top")).toHaveAttribute("aria-disabled", "true");
  });

  test("a folder cannot move into itself", async () => {
    const { user } = await show();
    await choose(user, "Programming", "Move to…");
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.getAllByRole("option").map((option) => option.textContent)).toEqual(["Databases"]);
  });

  test("a move that is not stored goes back, with a message", async () => {
    const answer = later<void>();
    const { user } = await show({ moveNode: () => answer.promise });
    await focusOn("Databases");
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(outline()[0]).toBe("Databases");
    await act(async () => answer.reject("storage"));
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
    expect(outline()).toEqual(all);
    expect(focused()).toBe("Databases");
  });

  test("Remove from this folder is there only for a feed with another place", async () => {
    const { user } = await show();
    await user.click(optionsOf(await row("Lowlevel Notes")));
    expect(screen.queryByRole("menuitem", { name: "Remove from this folder" })).toBeNull();
    await user.keyboard("{Escape}");
    await choose(user, "Query Plan", "Remove from this folder", 1);
    expect(outline()).toEqual(all.toSpliced(7, 1));
    await user.click(optionsOf(await row("Query Plan")));
    expect(screen.queryByRole("menuitem", { name: "Remove from this folder" })).toBeNull();
  });

  test("a whole folder can be marked as done", async () => {
    const { api, user } = await show();
    await choose(user, "Databases", "Mark all as done");
    expect(await screen.findByText(/articles marked as done/)).toBeVisible();
    expect((await api.articlesIn({ type: "folder", id: "databases" }, null)).items).toHaveLength(0);
  });

  test("a feed is important or not in the menu too", async () => {
    const { api, user } = await show();
    await user.click(optionsOf(await row("Desk Software")));
    await user.click(screen.getByRole("menuitemcheckbox", { name: "Important feed" }));
    await waitFor(async () => expect((await api.feeds()).find(({ id }) => id === "desk")).toMatchObject({ important: true }));
  });
});

describe("removing", () => {
  test("a folder goes at once, what it held is one level up, and Undo brings it back", async () => {
    const answer = later<void>();
    const base = createSampleApi();
    const { user } = await show({ removeFolder: (id) => answer.promise.then(() => base.removeFolder(id)) }, "one_list", base);
    await choose(user, "En español", "Remove folder");
    expect(outline().slice(0, 5)).toEqual(["Programming", "-Query Plan", "-Lowlevel Notes", "-Cuaderno de Código", "-El Faro Técnico"]);
    expect(await screen.findByText("En español was removed. Its feeds stay.")).toBeVisible();
    // The focus stays in the tree, on what took its place.
    await waitFor(() => expect(focused()).toBe("Cuaderno de Código"));
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await act(async () => answer.resolve());
    await waitFor(() => expect(outline()).toEqual(all));
  });

  test("a folder that could not be removed comes back, with a message and nothing to undo", async () => {
    const { user } = await show({ removeFolder: () => Promise.reject("storage") });
    await choose(user, "Databases", "Remove folder");
    expect(await screen.findByText(en.home.not_stored)).toBeVisible();
    expect(outline()).toEqual(all);
    await waitFor(() => expect(focused()).toBe("Databases"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());
  });

  test("a feed goes from all its folders, says so, and comes back to all", async () => {
    const { user } = await show();
    await choose(user, "Query Plan", "Remove feed");
    expect(await named("Query Plan")).toEqual([]);
    expect(await screen.findByText("Query Plan was removed from all its folders. Your saved articles stay.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(outline()).toEqual(all));
    await choose(user, "Desk Software", "Remove feed");
    expect(await screen.findByText("Desk Software was removed. Your saved articles stay.")).toBeVisible();
  });

  test.each([["Databases", "Remove folder"], ["Query Plan", "Remove feed"]])(
    "when the open list of %s is removed, Home is shown", async (name, action) => {
      const { user } = await show();
      await user.click(await row(name));
      await waitFor(() => expect(title()).toHaveTextContent(name));
      await choose(user, name, action);
      await waitFor(() => expect(title()).toHaveTextContent("Home"));
      expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(3);
    });

  test("an article stays open when the list of its folder is removed", async () => {
    const { user } = await show();
    await user.click(await row("Databases"));
    await waitFor(() => expect(selectedRow()).toHaveFocus());
    await user.keyboard("{Enter}");
    await openReader();
    await choose(user, "Databases", "Remove folder");
    expect(opened()).toBeInTheDocument();
  });

  test("a feed that goes away while its menu is open leaves no menu behind", async () => {
    const { api, user } = await show();
    await user.click(optionsOf(await row("Desk Software")));
    await act(() => api.removeFeed("desk"));
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await act(() => api.restoreFeed("desk"));
    await waitFor(async () => expect(await named("Desk Software")).toHaveLength(1));
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

test("the store that announces nothing shows a changed tree all the same", async () => {
  const { user } = await show({}, "one_list", createSampleApi(undefined, { isSilent: true }));
  await choose(user, "Databases", "Remove folder");
  await waitFor(() => expect(outline()[6]).toBe("Query Plan"));
  await user.click(screen.getByRole("button", { name: "Undo" }));
  await waitFor(() => expect(outline()).toEqual(all));
});

test("the list of a folder without a name has the title that the tree gives it", async () => {
  const folders = async (): Promise<TreeNode[]> => [{ type: "folder", id: "none", name: " ", children: [] }];
  const { user } = await show({ folders, articlesIn: async () => ({ items: [card("x")], next: null, moment: null }) });
  await user.click(await row("Untitled"));
  await waitFor(() => expect(title()).toHaveTextContent("Untitled"));
});

test("a change from elsewhere keeps the row of the focus", async () => {
  const { api } = await show();
  await focusOn("Desk Software");
  await act(() => api.moveNode("code", null, null));
  await announce(api);
  expect(outline()[0]).toBe("Databases");
  expect(focused()).toBe("Desk Software");
});

test.each(languages)("in %s, every action has its text", async (language, texts) => {
  await i18n.changeLanguage(language);
  const { user } = await show();
  await user.click(optionsOf((await named("Query Plan"))[1]!));
  const own = texts.folders;
  for (const name of [own.move_up, own.move_down, own.move_top, own.move_to, own.remove_place, texts.feeds.menu.remove]) expect(item(name)).toBeVisible();
  await user.keyboard("{Escape}");
  await user.click(optionsOf(await row("Databases")));
  for (const name of [own.new_inside, own.move_to, own.close_all, own.remove]) expect(item(name)).toBeVisible();
});

describe("the icons", () => {
  const icon = (row: Element) => row.querySelector("[data-icon]");
  const file = "a".repeat(64);

  test("stand before each feed, where folders have their arrow, and are not heard", async () => {
    await show();
    for (const one of rows()) {
      const isFolder = one.hasAttribute("aria-expanded");
      expect(one.querySelector("[data-toggle]") !== null).toBe(isFolder);
      expect(icon(one) !== null).toBe(!isFolder);
      if (!isFolder) expect(one.firstElementChild).toContainElement(icon(one) as HTMLElement);
    }
    // It has no file.
    const oficina = await row("Oficina Digital");
    expect(icon(oficina)).toHaveAttribute("data-letter", "O");
    expect(oficina).toHaveAccessibleName(/^Oficina Digital/);
    expect(within(tree()).queryByRole("img")).toBeNull();
  });

  test("one that arrives shows, and nothing else changes", async () => {
    let feeds = [sampleFeed("a", "Atlas"), sampleFeed("b", "Boats")];
    const { api } = await show({ feeds: async () => feeds, folders: async () => [] });
    const [atlas, boats] = rows();
    expect(icon(atlas!)!.localName).toBe("span");
    const before = [atlas!.className, atlas!.textContent, boats!.textContent];
    feeds = [{ ...feeds[0]!, icon: file }, feeds[1]!];
    await announce(api);
    await waitFor(() => expect(icon(atlas!)!.localName).toBe("img"));
    expect([atlas!.className, atlas!.textContent, boats!.textContent]).toEqual(before);
  });

  test("a feed without a title has the letter of the name that is shown", async () => {
    await show({ feeds: async () => [sampleFeed("a", "", { site: "https://www.atlas.example/" })], folders: async () => [] });
    expect(icon(rows()[0]!)).toHaveAttribute("data-letter", nameOf(rows()[0]!)[0]!.toUpperCase());
  });

  test("with 1,000 feeds no more is drawn than before", async () => {
    await show(manyFeeds(1000));
    await resize({ window: 600, row: 28 });
    expect(rows().length).toBeLessThan(50);
    expect(tree().querySelectorAll("[data-icon]")).toHaveLength(rows().length);
  });

  test("are larger on the Feeds screen", async () => {
    const { user } = await show();
    await user.click(goFeeds());
    const wide = await screen.findByRole("tree", { name: "Your feeds" });
    const icons = wide.querySelectorAll("[data-icon]");
    expect(icons.length).toBeGreaterThan(5);
    for (const one of icons) expect(one).toHaveClass("size-8");
    for (const one of tree().querySelectorAll("[data-icon]")) expect(one).toHaveClass("size-4");
  });
});
