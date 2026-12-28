import { act, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import en from "../locales/en.json";
import { announce, goFeeds, later, setUpBrowser, title } from "../home/testing";
import { choose, focused, focusOn, item, named, optionsOf, outline, row, show } from "./testing";

setUpBrowser();

/** Asks for a folder in Databases, and the store does not answer yet. It can announce the folder before. */
async function make({ isAnnounced = false } = {}) {
  const base = createSampleApi();
  const answer = later<void>();
  const createFolder: typeof base.createFolder = async (parent, name) => {
    if (!isAnnounced) await answer.promise;
    const id = await base.createFolder(parent, name);
    await answer.promise;
    return id;
  };
  const moveNode = vi.fn(base.moveNode);
  const { api, user } = await show({ createFolder, moveNode }, "one_list", base);
  await choose(user, "Databases", "New folder inside…");
  await user.type(await screen.findByRole("textbox", { name: "Name" }), "SQLite{Enter}");
  await waitFor(() => expect(focused()).toBe("Databases"));
  return { api, user, moveNode, finish: () => act(async () => answer.resolve()) };
}

test("a folder that is still being made offers no actions", async () => {
  const { user, moveNode, finish } = await make();
  const target = await focusOn("SQLite");
  expect(target).toHaveAttribute("aria-disabled", "true");
  expect(within(target).queryByRole("button")).toBeNull();
  await user.keyboard("{Enter}{Shift>}{F10}{/Shift}{Alt>}{ArrowUp}{/Alt}");
  await user.click(target);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(title()).toHaveTextContent("Home");
  // Nothing can go before it or into it.
  await focusOn("Query Plan", 1);
  await user.keyboard("{Alt>}{ArrowDown}{/Alt}");
  expect(moveNode).not.toHaveBeenCalled();
  await user.click(optionsOf((await named("Query Plan"))[1]!));
  expect(item("Move down")).toHaveAttribute("aria-disabled", "true");
  await user.keyboard("{Escape}");
  await choose(user, "Desk Software", "Move to…");
  await user.keyboard("sqlite");
  expect(screen.queryByRole("option")).toBeNull();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(focused()).toBe("Desk Software"));

  await focusOn("SQLite");
  await finish();
  await waitFor(async () => expect(await row("SQLite")).not.toHaveAttribute("aria-disabled"));
  expect(focused()).toBe("SQLite");
});

test("it takes the focus when that is still where it was", async () => {
  const { finish } = await make();
  await finish();
  await waitFor(() => expect(focused()).toBe("SQLite"));
});

test("it leaves the focus alone when people went on", async () => {
  const { finish } = await make();
  await focusOn("Programming");
  await finish();
  await waitFor(async () => expect(await row("SQLite")).not.toHaveAttribute("aria-disabled"));
  expect(focused()).toBe("Programming");
});

test("it leaves the focus alone when that is outside the tree", async () => {
  const { user, finish } = await make();
  await user.keyboard("j");
  const article = document.activeElement;
  await finish();
  await waitFor(async () => expect(await row("SQLite")).not.toHaveAttribute("aria-disabled"));
  expect(article).toHaveFocus();
});

test("it shows once, also when the store announces it before it answers", async () => {
  const { api, finish } = await make({ isAnnounced: true });
  await announce(api);
  await waitFor(async () => expect((await api.folders())[1]).toMatchObject({ children: [{}, { name: "SQLite" }] }));
  expect(await named("SQLite")).toHaveLength(1);
  await finish();
  await waitFor(() => expect(outline().filter((name) => name === "-SQLite")).toHaveLength(1));
});

test("clicking it or Enter opens nothing", async () => {
  const base = createSampleApi();
  const articlesIn = vi.fn(base.articlesIn);
  const answer = later<string>();
  const { user } = await show({ articlesIn, createFolder: () => answer.promise }, "one_list", base);
  await choose(user, "Databases", "New folder inside…");
  await user.type(await screen.findByRole("textbox", { name: "Name" }), "SQLite{Enter}");
  await user.click(await row("SQLite"));
  await focusOn("SQLite");
  await user.keyboard("{Enter} ");
  expect(articlesIn).not.toHaveBeenCalled();
});

test("a new folder stays when it cannot be put first", async () => {
  const base = createSampleApi();
  const moveNode = vi.fn(() => Promise.reject("storage"));
  const { user } = await show({ moveNode }, "one_list", base);
  await user.click(goFeeds());
  await user.click(await screen.findByRole("button", { name: "New folder" }));
  await user.type(await screen.findByRole("textbox", { name: "Name" }), "Later{Enter}");
  await waitFor(() => expect(moveNode).toHaveBeenCalledOnce());
  await waitFor(async () => expect((await base.folders()).at(-1)).toMatchObject({ name: "Later" }));
  await waitFor(async () => expect(await named("Later")).toHaveLength(1));
  expect(await row("Later")).not.toHaveAttribute("aria-disabled");
  expect(screen.queryByText(en.home.not_stored)).toBeNull();
});
