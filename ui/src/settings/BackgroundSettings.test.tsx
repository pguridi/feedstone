import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { later, setUpBrowser } from "../home/testing";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

const texts = en.settings.background;

async function show(changes: Partial<Api> = {}, { home, settings } = en as Pick<typeof en, "home" | "settings">) {
  const api: Api = { ...createSampleApi(), ...changes };
  render(
    <ApiContext value={api}>
      <App />
    </ApiContext>,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: home.views.settings }));
  const section = within(await screen.findByRole("region", { name: settings.background.title }));
  return { api, user, section, login: () => section.findByRole("checkbox", { name: settings.background.login }) };
}

test("the app keeps running until the user turns that off", async () => {
  const { api, user, section } = await show();
  const box = section.getByRole("checkbox", { name: texts.keep_running });
  expect(box).toBeChecked();
  await user.click(box);
  expect(box).not.toBeChecked();
  await waitFor(async () => expect(await api.settings()).toMatchObject({ keep_running: false }));
});

test("opening at login is off until the user turns it on", async () => {
  const { api, user, login } = await show();
  expect(await login()).not.toBeChecked();
  await user.click(await login());
  expect(await login()).toBeChecked();
  expect(await api.launchAtLogin()).toBe(true);
  await user.click(await login());
  expect(await login()).not.toBeChecked();
  expect(await api.launchAtLogin()).toBe(false);
});

test("both work with the keyboard", async () => {
  const { user, section, login } = await show();
  await login();
  section.getByRole("checkbox", { name: texts.keep_running }).focus();
  await user.tab();
  expect(await login()).toHaveFocus();
  await user.keyboard(" ");
  expect(await login()).toBeChecked();
  expect(await login()).toHaveFocus();
});

test("where the app cannot open at login there is no switch", async () => {
  const launchAtLogin = vi.fn(() => Promise.reject("not_allowed"));
  const { section } = await show({ launchAtLogin });
  await waitFor(() => expect(launchAtLogin).toHaveBeenCalled());
  await act(async () => {});
  expect(section.getAllByRole("checkbox")).toHaveLength(1);
  expect(section.queryByText(texts.login)).toBeNull();
});

test.each([
  ["storage", texts.login_failed],
  ["refused", texts.login_move],
])("a failure with %s says so and shows what is true", async (code, text) => {
  const base = createSampleApi();
  const setLaunchAtLogin = vi.fn(base.setLaunchAtLogin).mockRejectedValueOnce(code);
  const { user, section, login } = await show({ ...base, setLaunchAtLogin });
  await user.click(await login());
  expect(await section.findByRole("alert")).toHaveTextContent(text);
  expect(await login()).not.toBeChecked();
  await user.click(await login());
  expect(section.queryByRole("alert")).toBeNull();
  expect(await login()).toBeChecked();
});

test("turning it off can fail too, and then it is still on", async () => {
  const { user, section, login } = await show({
    launchAtLogin: async () => true,
    setLaunchAtLogin: () => Promise.reject("storage"),
  });
  await user.click(await login());
  expect(await section.findByRole("alert")).toHaveTextContent(texts.login_failed);
  expect(await login()).toBeChecked();
});

test("an answer that is not what was asked for counts as a failure", async () => {
  const { user, section, login } = await show({ setLaunchAtLogin: async () => false });
  await user.click(await login());
  expect(await section.findByRole("alert")).toHaveTextContent(texts.login_failed);
  expect(await login()).not.toBeChecked();
});

test("while it changes, another click does nothing", async () => {
  const answer = later<boolean>();
  const setLaunchAtLogin = vi.fn(() => answer.promise);
  const { user, login } = await show({ setLaunchAtLogin });
  await user.click(await login());
  expect(await login()).toBeChecked();
  await user.click(await login());
  expect(setLaunchAtLogin).toHaveBeenCalledOnce();
  await act(async () => answer.resolve(true));
  expect(await login()).toBeChecked();
});

test("a change from outside shows when the window has the focus again", async () => {
  let isOn = true;
  const { section, login } = await show({ launchAtLogin: async () => isOn });
  expect(await login()).toBeChecked();
  isOn = false;
  fireEvent.focus(window);
  await waitFor(() => expect(section.getByRole("checkbox", { name: texts.login })).not.toBeChecked());
});

test("an answer from before a click does not undo it", async () => {
  const old = later<boolean>();
  const launchAtLogin = vi.fn(async () => false);
  const setLaunchAtLogin = vi.fn(async () => true);
  const { user, login } = await show({ launchAtLogin, setLaunchAtLogin });
  await login();
  launchAtLogin.mockReturnValueOnce(old.promise);
  fireEvent.focus(window);
  await user.click(await login());
  expect(await login()).toBeChecked();
  await act(async () => old.resolve(false));
  expect(await login()).toBeChecked();
});

test("while it changes, the focus asks nothing", async () => {
  const answer = later<boolean>();
  const launchAtLogin = vi.fn(async () => false);
  const { user, login } = await show({ launchAtLogin, setLaunchAtLogin: () => answer.promise });
  await user.click(await login());
  launchAtLogin.mockClear();
  fireEvent.focus(window);
  expect(launchAtLogin).not.toHaveBeenCalled();
  await act(async () => answer.resolve(true));
  expect(await login()).toBeChecked();
});

test("it needs no settings of the app", async () => {
  const { section, login } = await show({ settings: () => Promise.reject("storage") });
  expect(await login()).not.toBeChecked();
  expect(section.getAllByRole("checkbox")).toHaveLength(1);
});

describe.each([["en", en], ["es", es], ["pt", pt]] as const)("in %s", (language, file) => {
  test("each switch says what it does", async () => {
    const api = createSampleApi();
    await api.saveSettings({ ...(await api.settings()), language });
    const { section, login } = await show(api, file);
    const { keep_running, keep_running_text, login_text } = file.settings.background;
    expect(section.getByRole("checkbox", { name: keep_running })).toHaveAccessibleDescription(keep_running_text);
    expect(await login()).toHaveAccessibleDescription(login_text);
  });
});
