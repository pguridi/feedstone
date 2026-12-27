import { readFileSync } from "node:fs";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import type { Settings } from "@/api";
import { createSampleApi } from "@/api/sample";
import { palettes } from "./appearance";
import { showReader } from "./testing";

async function open() {
  const shown = showReader();
  await userEvent.click(await screen.findByRole("button", { name: "Reading settings" }));
  return shown;
}
const style = () => screen.getByRole("article").style;
const surface = () => screen.getByRole("region", { name: "The title" }).style;

test.each([
  ["Text size", "22", "size", 22, () => style().fontSize, "22px"],
  ["Line width", "80", "width", 80, () => style().maxWidth, "80ch"],
  ["Line spacing", "1.9", "spacing", 1.9, () => style().lineHeight, "1.9"],
] as const)("%s changes the page and is saved", async (label, value, key, saved, read, expected) => {
  const { api } = await open();
  fireEvent.change(screen.getByRole("slider", { name: label }), { target: { value } });
  expect(read()).toBe(expected);
  await waitFor(async () => expect((await api.settings()).reader[key]).toBe(saved));
});

test("the sliders have the limits of the contract", async () => {
  await open();
  const limits = screen.getAllByRole("slider").map((slider) => [slider.getAttribute("min"), slider.getAttribute("max")]);
  expect(limits).toEqual([["14", "26"], ["48", "90"], ["1.3", "2"]]);
});

test.each([
  ["Serif", "serif", /^ui-serif, "?New York/],
  ["Alternative serif", "serif_alt", /^Charter/],
  ["Sans serif", "sans", /^-apple-system/],
  ["Monospace", "mono", /^ui-monospace, "?SF Mono/],
] as const)("the font %s changes the page and is saved", async (label, font, family) => {
  const { api } = await open();
  // Start from another one, since choosing the chosen one changes nothing.
  await userEvent.click(screen.getByRole("radio", { name: font === "mono" ? "Serif" : "Monospace" }));
  await userEvent.click(screen.getByRole("radio", { name: label }));
  expect(style().fontFamily).toMatch(family);
  await waitFor(async () => expect((await api.settings()).reader.font).toBe(font));
});

test.each([
  ["White", "white"],
  ["Sepia", "sepia"],
  ["Night", "night"],
] as const)("the background %s changes the page and is saved, and Automatic goes back", async (label, background) => {
  const { api } = await open();
  await userEvent.click(screen.getByRole("radio", { name: label }));
  expect(surface().getPropertyValue("--background")).toBe(palettes[background]!["--background"]);
  await waitFor(async () => expect((await api.settings()).reader.background).toBe(background));
  await userEvent.click(screen.getByRole("radio", { name: "Automatic" }));
  expect(surface().getPropertyValue("--background")).toBe("");
});

test("saved settings are used from the start", async () => {
  const settings = await createSampleApi().settings();
  settings.reader = { font: "mono", size: 24, width: 50, spacing: 1.4, background: "sepia" };
  showReader({}, { settings: async () => settings });
  await screen.findByRole("article");
  expect(style().fontSize).toBe("24px");
  expect(surface().getPropertyValue("--background")).toBe(palettes.sepia!["--background"]);
});

test("the article is shown even when the settings cannot be read", async () => {
  showReader({}, { settings: () => Promise.reject("storage") });
  expect(await screen.findByRole("article")).toBeVisible();
});

test("saving keeps settings that changed elsewhere, and ends with the last value", async () => {
  const { api } = await open();
  await api.saveSettings({ ...(await api.settings()), theme: "dark", language: "pt" });
  const slider = screen.getByRole("slider", { name: "Text size" });
  for (const value of ["19", "20", "21", "25"]) fireEvent.change(slider, { target: { value } });
  await waitFor(async () => expect((await api.settings()).reader.size).toBe(25));
  expect(await api.settings()).toMatchObject({ theme: "dark", language: "pt" });
});

test("moving a slider does not queue one save per step", async () => {
  const saved: ((settings: Settings) => void)[] = [];
  const saveSettings = vi.fn(() => new Promise<Settings>((resolve) => saved.push(resolve)));
  showReader({}, { saveSettings });
  await userEvent.click(await screen.findByRole("button", { name: "Reading settings" }));
  const slider = screen.getByRole("slider", { name: "Text size" });
  fireEvent.change(slider, { target: { value: "19" } });
  await waitFor(() => expect(saveSettings).toHaveBeenCalledOnce());
  for (const value of ["20", "21", "22"]) fireEvent.change(slider, { target: { value } });
  saved[0]!(await createSampleApi().settings());
  await waitFor(() => expect(saveSettings).toHaveBeenCalledTimes(2));
  expect(saveSettings).toHaveBeenLastCalledWith(
    expect.objectContaining({ reader: expect.objectContaining({ size: 22 }) }),
  );
});

test("a failed save says so, and the page keeps the change", async () => {
  showReader({}, { saveSettings: () => Promise.reject("storage") });
  await userEvent.click(await screen.findByRole("button", { name: "Reading settings" }));
  fireEvent.change(screen.getByRole("slider", { name: "Text size" }), { target: { value: "20" } });
  expect(await screen.findByRole("alert")).toHaveTextContent("could not be saved");
  expect(style().fontSize).toBe("20px");
});

test("Escape closes the panel and is marked as used, so that the article stays open", async () => {
  await open();
  const seen: boolean[] = [];
  const listen = (event: KeyboardEvent) => seen.push(event.defaultPrevented);
  window.addEventListener("keydown", listen);
  await userEvent.keyboard("{Escape}{Escape}");
  window.removeEventListener("keydown", listen);
  expect(screen.queryByRole("slider")).toBeNull();
  expect(seen).toEqual([true, false]);
});

/** WCAG contrast between two colours written as #rgb or #rrggbb. */
function contrast(a: string, b: string) {
  const luminance = (hex: string) => {
    const digits = hex.length === 4 ? [...hex.slice(1)].map((d) => d + d) : hex.slice(1).match(/../g)!;
    const [r, g, blue] = digits.map((d) => {
      const c = parseInt(d, 16) / 255;
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r! + 0.7152 * g! + 0.0722 * blue!;
  };
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light! + 0.05) / (dark! + 0.05);
}

const css = readFileSync("src/index.css", "utf8");
const theme = (selector: string) =>
  Object.fromEntries(
    [...css.split(`\n${selector} {`)[1]!.split("}")[0]!.matchAll(/(--[\w-]+): (#\w+);/g)].map((m) => [m[1], m[2]]),
  ) as Record<string, string>;

test.each([
  ["auto, light", theme(":root")],
  ["auto, dark", theme(".dark")],
  ...Object.entries(palettes),
])("every text on the background %s has a contrast of at least 4.5", (_name, colours) => {
  for (const text of ["--foreground", "--muted-foreground", "--primary"]) {
    for (const behind of ["--background", "--muted"]) {
      expect(contrast(colours[text]!, colours[behind]!), `${text} on ${behind}`).toBeGreaterThanOrEqual(4.5);
    }
  }
  expect(contrast(colours["--accent-foreground"]!, colours["--accent"]!)).toBeGreaterThanOrEqual(4.5);
});
