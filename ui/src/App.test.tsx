import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "./App";
import type { Api } from "./api";
import { ApiContext } from "./api/context";
import { createSampleApi } from "./api/sample";
import { home, setUpBrowser } from "./home/testing";
import i18n from "./i18n";

setUpBrowser();
afterEach(async () => {
  vi.restoreAllMocks();
  document.documentElement.classList.remove("dark");
  await i18n.changeLanguage("en");
});

function show(changes: Partial<Api> = {}) {
  render(
    <ApiContext value={{ ...createSampleApi(), ...changes }}>
      <App />
    </ApiContext>,
  );
}

test.each([
  ["en-US", "Home"],
  ["es-UY", "Inicio"],
  ["pt-BR", "Início"],
])("with the system in %s the title is %s", async (system, title) => {
  vi.spyOn(navigator, "languages", "get").mockReturnValue([system]);
  show();
  expect(await screen.findByRole("heading", { level: 1, name: title })).toBeVisible();
  expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(10);
});

test("the language and theme from settings are used", async () => {
  const settings = await createSampleApi().settings();
  show({ settings: async () => ({ ...settings, language: "pt", theme: "dark" }) });
  expect(await screen.findByRole("heading", { name: "Início" })).toBeVisible();
  expect(document.documentElement).toHaveClass("dark");
});

test("a reading change does not set the language again, which would render every text", async () => {
  const setLanguage = vi.spyOn(i18n, "changeLanguage");
  show();
  await userEvent.click((await screen.findAllByRole("listitem"))[0]!.querySelector("button")!);
  await userEvent.click(await screen.findByRole("button", { name: "Reading settings" }));
  setLanguage.mockClear();
  fireEvent.change(await screen.findByRole("slider", { name: "Text size" }), { target: { value: "22" } });
  await waitFor(() => expect(screen.getByRole("article", { hidden: true }).style.fontSize).toBe("22px"));
  expect(setLanguage).not.toHaveBeenCalled();
});

test("an empty Home says so", async () => {
  show({ home: async () => home() });
  expect(await screen.findByText("Nothing to read yet")).toBeVisible();
});

test("a failure is announced", async () => {
  show({ home: () => Promise.reject("storage") });
  expect(await screen.findByRole("alert")).toHaveTextContent("Your articles could not be loaded");
});

test("settings that fail to load have their own message, and Home still works", async () => {
  show({ settings: () => Promise.reject("storage") });
  expect(await screen.findByText(/Your settings could not be loaded/)).toBeVisible();
  expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(5);
  expect(screen.queryByText(/Your articles could not be loaded/)).toBeNull();
});

test("when both fail, both say so, whatever the code", async () => {
  show({ settings: () => Promise.reject("unknown"), home: () => Promise.reject("unknown") });
  expect(await screen.findByText(/Your settings could not be loaded/)).toBeVisible();
  expect(await screen.findByText(/Your articles could not be loaded/)).toBeVisible();
});
