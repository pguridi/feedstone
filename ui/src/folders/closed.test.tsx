import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test } from "vitest";
import { App } from "../App";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { setUpBrowser, title } from "../home/testing";
import { choose, focused, focusOn, item, optionsOf, outline, row, show, sidebar, toggle } from "./testing";

setUpBrowser();

async function start(api: Api) {
  const { unmount } = render(<ApiContext value={api}><App /></ApiContext>);
  await screen.findByRole("navigation");
  await sidebar().findAllByRole("treeitem");
  return { user: userEvent.setup(), unmount };
}

test("closed folders are closed after a restart too", async () => {
  const api = createSampleApi();
  const { user, unmount } = await start(api);
  await user.click(toggle(await row("Programming")));
  await waitFor(async () => expect(await api.settings()).toMatchObject({ closed_folders: ["code"] }));
  unmount();
  await start(api);
  expect(outline().slice(0, 2)).toEqual(["Programming", "Databases"]);
});

test("settings that did not load at the start keep their closed folders", async () => {
  const base = createSampleApi();
  await base.saveSettings({ ...(await base.settings()), closed_folders: ["databases"] });
  let isBroken = true;
  const { user } = await start({ ...base, settings: () => (isBroken ? Promise.reject("storage") : base.settings()) });
  isBroken = false;
  await user.click(toggle(await row("Programming")));
  expect(await row("Programming")).toHaveAttribute("aria-expanded", "false");
  // Now they are known, but not which folders to add to them.
  await user.click(screen.getByRole("button", { name: "Settings" }));
  await user.click(await screen.findByRole("button", { name: "Try again" }));
  await screen.findByRole("radio", { name: /^Dark/ });
  await user.click(toggle(await row("Programming")));
  await user.click(toggle(await row("Programming")));
  await act(async () => {});
  expect(await base.settings()).toMatchObject({ closed_folders: ["databases"] });
});

test("a folder that is gone is not remembered", async () => {
  const api = createSampleApi();
  const { user } = await start(api);
  await user.click(toggle(await row("Databases")));
  await choose(user, "Databases", "Remove folder");
  await user.click(toggle(await row("Programming")));
  await waitFor(async () => expect(await api.settings()).toMatchObject({ closed_folders: ["code"] }));
});

test("a version of the store that does not keep them leaves them closed until the app ends", async () => {
  const base = createSampleApi();
  const saveSettings: Api["saveSettings"] = async (next) => {
    const kept = await base.saveSettings(next);
    delete kept.closed_folders;
    return kept;
  };
  const { user } = await start({ ...base, saveSettings });
  await user.click(toggle(await row("Programming")));
  await user.click(toggle(await row("Databases")));
  await waitFor(async () => expect(await base.settings()).toMatchObject({ closed_folders: ["code", "databases"] }));
  expect(outline().slice(0, 2)).toEqual(["Programming", "Databases"]);
  expect(await row("Programming")).toHaveAttribute("aria-expanded", "false");
});

test("the menu of a folder closes and opens all", async () => {
  const { user } = await show();
  const all = outline();
  await choose(user, "En español", "Close all folders");
  expect(outline().slice(0, 3)).toEqual(["Programming", "Databases", "Desk Software"]);
  // The focus goes to the folder that has it now.
  await waitFor(() => expect(focused()).toBe("Programming"));
  await user.click(optionsOf(await row("Databases")));
  await user.click(item("Open all folders"));
  expect(outline()).toEqual(all);
  await waitFor(() => expect(focused()).toBe("Databases"));
});

test("a closed folder shows that the open list is in it", async () => {
  const { user } = await show();
  await user.click(await row("Cuaderno de Código"));
  await waitFor(() => expect(title()).toHaveTextContent("Cuaderno de Código"));
  const inner = await row("En español");
  await user.click(toggle(inner));
  expect(inner).toHaveAttribute("aria-current", "true");
  await user.click(toggle(await row("Programming")));
  expect(await row("Programming")).toHaveAttribute("aria-current", "true");
  expect(await row("Databases")).not.toHaveAttribute("aria-current");
  await user.click(toggle(await row("Programming")));
  expect(await row("Programming")).not.toHaveAttribute("aria-current");
});

test("closing a folder around the row of the focus gives it to the folder", async () => {
  const { user } = await show();
  await focusOn("El Faro Técnico");
  await user.click(toggle(await row("Programming")));
  await waitFor(() => expect(focused()).toBe("Programming"));
});
