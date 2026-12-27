import { afterEach, expect, test, vi } from "vitest";
import { applyTheme } from "./theme";

const isDark = () => document.documentElement.classList.contains("dark");

function system(dark: boolean) {
  const query = Object.assign(new EventTarget(), { matches: dark });
  vi.stubGlobal("matchMedia", () => query);
  return (next: boolean) => {
    query.matches = next;
    query.dispatchEvent(new Event("change"));
  };
}

afterEach(() => vi.unstubAllGlobals());

test("a chosen theme ignores the system", () => {
  const change = system(true);
  applyTheme("light");
  expect(isDark()).toBe(false);
  change(true);
  expect(isDark()).toBe(false);
  applyTheme("dark");
  expect(isDark()).toBe(true);
});

test("auto follows the system until it is stopped", () => {
  const change = system(false);
  const stop = applyTheme("auto");
  expect(isDark()).toBe(false);
  change(true);
  expect(isDark()).toBe(true);
  stop();
  change(false);
  expect(isDark()).toBe(true);
});
