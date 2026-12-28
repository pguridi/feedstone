import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api, UpdateError, UpdateInfo } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { later, setUpBrowser } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

const none: UpdateInfo = { version: "1.0.0", channel: "stable", ready: null };
const ready: UpdateInfo = { ...none, ready: "1.1.0" };
const readyText = "Version 1.1.0 is ready. Restart feedstone when it suits you.";

/** The app, and what its events would do. */
async function show(changes: Partial<Api> = {}) {
  const heard = { changed: new Set<() => void>(), chosen: new Set<() => void>() };
  const hear = (set: Set<() => void>) => (callback: () => void) => {
    set.add(callback);
    return () => void set.delete(callback);
  };
  const api: Api = {
    ...createSampleApi(),
    updateInfo: async () => none,
    onUpdateChanged: hear(heard.changed),
    onCheckUpdatesChosen: hear(heard.chosen),
    ...changes,
  };
  render(
    <ApiContext value={api}>
      <App />
    </ApiContext>,
  );
  await screen.findByRole("main");
  const tell = (set: Set<() => void>) => act(async () => set.forEach((callback) => callback()));
  return {
    api,
    user: userEvent.setup(),
    change: () => tell(heard.changed),
    choose: async () => {
      // The updates and the main window listen, a moment after the window is there.
      await waitFor(() => expect(heard.chosen.size).toBe(2));
      await tell(heard.chosen);
    },
  };
}

const section = async () => within(await screen.findByRole("region", { name: "Updates" }));
const openSettings = (user: ReturnType<typeof userEvent.setup>) =>
  user.click(screen.getByRole("button", { name: "Settings" }));
const sidebar = () => within(screen.getByRole("navigation"));
const check = { name: "Check for updates" };
const restart = { name: "Restart to update" };

test("an update that becomes ready is offered quietly, and restarts only on a click", async () => {
  const updateInfo = vi.fn(async () => none);
  const restartToUpdate = vi.fn(() => new Promise<void>(() => {}));
  const { user, change } = await show({ updateInfo, restartToUpdate });
  expect(sidebar().queryByRole("button", restart)).toBeNull();
  updateInfo.mockResolvedValue(ready);
  await change();
  const button = await sidebar().findByRole("button", restart);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(restartToUpdate).not.toHaveBeenCalled();
  await user.click(button);
  expect(restartToUpdate).toHaveBeenCalledOnce();
  // It may have to wait for a refresh.
  expect(sidebar().getByRole("status")).toHaveTextContent(en.updates.restarting);
});

test("a restart that fails says why in Settings, and can be tried again", async () => {
  const restartToUpdate = vi.fn(() => Promise.reject("not_installed"));
  const { user } = await show({ updateInfo: async () => ready, restartToUpdate });
  await user.click(await sidebar().findByRole("button", restart));
  expect((await section()).getByRole("status")).toHaveTextContent(en.updates.errors.not_installed);
  await user.click(sidebar().getByRole("button", restart));
  expect(restartToUpdate).toHaveBeenCalledTimes(2);
});

test("a check says that it runs, and what it found", async () => {
  const answer = later<UpdateInfo>();
  const checkForUpdates = vi.fn(() => answer.promise);
  const { user } = await show({ checkForUpdates });
  await openSettings(user);
  const button = (await section()).getByRole("button", check);
  await user.click(button);
  const status = (await section()).getByRole("status");
  expect(status).toHaveTextContent(en.updates.checking);
  await user.click(button);
  expect(checkForUpdates).toHaveBeenCalledOnce();
  await act(async () => answer.resolve(ready));
  expect(status).toHaveTextContent(readyText);
  expect((await section()).getByRole("button", restart)).toBeVisible();
  checkForUpdates.mockResolvedValue(none);
  await user.click(button);
  expect(status).toHaveTextContent(en.updates.up_to_date);
  expect(screen.queryByRole("button", restart)).toBeNull();
});

test.each(Object.entries(en.updates.errors) as [UpdateError, string][])(
  "a check that ends with %s says so",
  async (error, text) => {
    const { user } = await show({ checkForUpdates: () => Promise.reject(error) });
    await openSettings(user);
    await user.click((await section()).getByRole("button", check));
    expect((await section()).getByRole("status")).toHaveTextContent(text);
  },
);

test("the menu of the system opens Settings and checks once", async () => {
  const checkForUpdates = vi.fn(async () => none);
  const { choose } = await show({ checkForUpdates });
  await choose();
  expect((await section()).getByRole("status")).toHaveTextContent(en.updates.up_to_date);
  expect(checkForUpdates).toHaveBeenCalledOnce();
});

test("the command menu does the same", async () => {
  const checkForUpdates = vi.fn(async () => none);
  const { user } = await show({ checkForUpdates });
  await user.click(sidebar().getByRole("button", { name: /^All commands|^Commands/ }));
  await user.click(await screen.findByRole("option", { name: /Check for updates/ }));
  expect((await section()).getByRole("status")).toHaveTextContent(en.updates.up_to_date);
  expect(checkForUpdates).toHaveBeenCalledOnce();
});

test("the automatic check can be turned off", async () => {
  const { api, user } = await show();
  await openSettings(user);
  const box = (await section()).getByRole("checkbox", { name: en.updates.automatic });
  expect(box).toBeChecked();
  expect(box).toHaveAccessibleDescription(en.updates.automatic_text);
  await user.click(box);
  expect(box).not.toBeChecked();
  await waitFor(async () => expect((await api.settings()).check_updates).toBe(false));
});

test("a local build says that it does not update, and offers nothing", async () => {
  const { user } = await show({ updateInfo: async () => ({ ...none, channel: "local" }) });
  await openSettings(user);
  const updates = await section();
  expect(updates.getByText(/Version 1\.0\.0\. Built on this computer/)).toBeVisible();
  expect(updates.queryByRole("button")).toBeNull();
  expect(updates.queryByRole("checkbox")).toBeNull();
});

test("without settings an update is still possible", async () => {
  const { user } = await show({ settings: () => Promise.reject("storage") });
  await openSettings(user);
  expect((await section()).getByRole("button", check)).toBeVisible();
  expect((await section()).queryByRole("checkbox")).toBeNull();
});

describe.each([["en", en], ["es", es], ["pt", pt]] as const)("in %s", (language, texts) => {
  test("an app that is too old for its data shows only that, and the way out", async () => {
    // The one of the system, because the settings cannot be read.
    await i18n.changeLanguage(language);
    const checkForUpdates = vi.fn(async () => ready);
    const tooNew = () => Promise.reject("too_new");
    const { user } = await show({ settings: tooNew, home: tooNew, checkForUpdates });
    const message = await screen.findByRole("alert");
    expect(message).toHaveTextContent(texts.too_new.title);
    expect(message).toHaveTextContent(texts.too_new.text);
    expect(screen.queryByRole("navigation")).toBeNull();
    await user.click(await screen.findByRole("button", { name: texts.commands.names.check_updates }));
    expect(await screen.findByRole("button", { name: texts.updates.restart })).toBeVisible();
    await act(() => i18n.changeLanguage("en"));
  });
});
