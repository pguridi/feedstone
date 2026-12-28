import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, test, vi } from "vitest";
import { App } from "../App";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { later, setUpBrowser } from "../home/testing";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();
afterEach(() => document.documentElement.classList.remove("dark"));

async function showSettings(api: Api, name = "Settings") {
  render(
    <ApiContext value={api}>
      <App />
    </ApiContext>,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name }));
  return user;
}

const choice = (name: string) => screen.getByRole("radio", { name });
const isDark = () => document.documentElement.classList.contains("dark");

test("the choices show what is set now", async () => {
  const api = createSampleApi();
  await api.saveSettings({ ...(await api.settings()), language: "en", theme: "light", layout: "three_panes" });
  await showSettings(api);
  for (const name of ["English", "Light", "Three panes"]) expect(choice(name)).toBeChecked();
  expect(screen.getAllByRole("radio", { checked: true })).toHaveLength(4);
});

test("the language changes at once and survives a restart", async () => {
  const api = createSampleApi();
  const user = await showSettings(api);
  await user.click(choice("Português (Brasil)"));
  expect(await screen.findByRole("heading", { level: 1, name: "Configurações" })).toBeVisible();
  expect(choice("Português (Brasil)")).toBeChecked();
  cleanup();
  await showSettings(api, "Configurações");
  expect(choice("Português (Brasil)")).toBeChecked();
});

test("the theme changes at once and survives a restart", async () => {
  const api = createSampleApi();
  const user = await showSettings(api);
  await user.click(choice("Dark"));
  expect(isDark()).toBe(true);
  cleanup();
  document.documentElement.classList.remove("dark");
  await showSettings(api);
  expect(isDark()).toBe(true);
  expect(choice("Dark")).toBeChecked();
});

test("the layout changes at once and survives a restart", async () => {
  const api = createSampleApi();
  const user = await showSettings(api);
  await user.click(choice("Three panes"));
  await user.click(screen.getByRole("button", { name: "Home" }));
  const nothingOpen = /to read the selected article here/;
  expect(await screen.findByText(nothingOpen)).toBeVisible();
  cleanup();
  await showSettings(api);
  expect(choice("Three panes")).toBeChecked();
});

test("the arrow keys move between choices", async () => {
  const user = await showSettings(createSampleApi());
  await user.click(choice("Light"));
  await user.keyboard("{ArrowDown}");
  expect(choice("Dark")).toBeChecked();
  expect(isDark()).toBe(true);
});

test("feeds are checked automatically until another interval is chosen", async () => {
  const api = createSampleApi();
  const user = await showSettings(api);
  const { interval } = en.settings;
  const group = within(screen.getByRole("group", { name: interval.title }));
  expect(group.getAllByRole("radio").map((radio) => (radio as HTMLInputElement).checked))
    .toEqual([true, false, false, false, false, false, false]);
  expect(group.getByRole("radio", { name: "Automatic" })).toHaveAccessibleDescription(interval.automatic_text);
  expect(screen.getByRole("group", { name: interval.title })).toHaveAccessibleDescription(/A feed can have its own/);
  await user.click(choice("Every 3 hours"));
  await waitFor(async () => expect(await api.settings()).toMatchObject({ interval: "h3" }));
});

test("the menu of a feed says what is in use after the interval of the app changed", async () => {
  const api = createSampleApi();
  await api.saveSettings({ ...(await api.settings()), interval: "h3" });
  const user = await showSettings(api);
  await user.click(choice("Automatic"));
  await waitFor(async () => expect(await api.settings()).toMatchObject({ interval: "automatic" }));
  await user.click((await screen.findAllByRole("button", { name: "Options for Query Plan" }))[0]!);
  await user.click(screen.getByRole("menuitem", { name: en.feeds.menu.interval }));
  expect(await screen.findByRole("menuitemradio", { name: "As in the app (automatic, now every 30 minutes)" })).toBeChecked();
});

test("a change keeps the reading settings that were stored meanwhile", async () => {
  const api = createSampleApi();
  const user = await showSettings(api);
  const stored = await api.settings();
  await api.saveSettings({ ...stored, reader: { ...stored.reader, size: 24 } });
  await user.click(choice("Dark"));
  await waitFor(async () => expect(await api.settings()).toMatchObject({ theme: "dark", reader: { size: 24 } }));
});

test("a change that is not stored is taken back, with a message", async () => {
  const user = await showSettings({ ...createSampleApi(), saveSettings: () => Promise.reject("storage") });
  await user.click(choice("Dark"));
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  expect(choice("Dark")).not.toBeChecked();
  expect(isDark()).toBe(false);
});

test("settings that fail to load can be tried again", async () => {
  const base = createSampleApi();
  const settings = vi.fn(base.settings).mockRejectedValueOnce("storage");
  const user = await showSettings({ ...base, settings });
  expect(await screen.findByRole("alert")).toHaveTextContent(en.settings.load_failed);
  expect(screen.queryByRole("radio")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(screen.getAllByRole("radio", { checked: true })).toHaveLength(4));
  expect(screen.queryByRole("alert")).toBeNull();
});

test("trying again shows that it works, and says when it fails again", async () => {
  const base = createSampleApi();
  const answer = later<never>();
  const settings = vi.fn(base.settings).mockRejectedValueOnce("storage").mockReturnValueOnce(answer.promise);
  const user = await showSettings({ ...base, settings });
  const button = await screen.findByRole("button", { name: "Try again" });
  await user.click(button);
  expect(button).toHaveAttribute("aria-disabled", "true");
  await user.click(button);
  expect(settings).toHaveBeenCalledTimes(2);
  expect(screen.queryByText("It failed again.")).toBeNull();
  await act(async () => answer.reject("storage"));
  expect(screen.getByRole("alert")).toHaveTextContent("It failed again.");
  expect(button).toHaveAttribute("aria-disabled", "false");
});

describe.each([["en", en], ["es", es], ["pt", pt]] as const)("in %s", (language, { settings, home }) => {
  test("each choice says what it does, and each layout has a drawing", async () => {
    const api = createSampleApi();
    await api.saveSettings({ ...(await api.settings()), language });
    await showSettings(api, home.views.settings);
    const { interval, theme, layout } = settings;
    const described = [
      [interval.title, interval.automatic, interval.automatic_text],
      [theme.title, theme.auto, theme.auto_text],
      [theme.title, theme.light, theme.light_text],
      [theme.title, theme.dark, theme.dark_text],
      [layout.title, layout.one_list, layout.one_list_text],
      [layout.title, layout.three_panes, layout.three_panes_text],
    ] as const;
    for (const [title, name, text] of described) {
      const group = within(screen.getByRole("group", { name: title }));
      expect(group.getByRole("radio", { name })).toHaveAccessibleDescription(text);
    }
    const drawings = screen.getByRole("group", { name: layout.title }).querySelectorAll("svg[aria-hidden]");
    expect(drawings).toHaveLength(2);
    expect(drawings[0]!.isEqualNode(drawings[1]!)).toBe(false);
  });
});
