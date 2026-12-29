import { afterEach, expect, test, vi } from "vitest";
import { pressedShortcut, shortcutLabel } from "./shortcuts";

afterEach(() => vi.restoreAllMocks());

test.each([
  ["MacIntel", "metaKey", "⌘K"],
  ["Win32", "ctrlKey", "Ctrl+K"],
])("on %s, mod is %s", (platform, held, label) => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue(platform);
  const press = new KeyboardEvent("keydown", { key: "k", [held]: true });
  expect(pressedShortcut(press)).toBe("mod+k");
  expect(shortcutLabel("mod+k")).toBe(label);
});

test.each([
  ["j", "J", "J"],
  ["mod+k", "⌘K", "Ctrl+K"],
  ["enter", "↵", "Enter"],
  ["escape", "Esc", "Esc"],
  ["alt+arrowup", "⌥↑", "Alt+↑"],
  ["shift+n", "⇧N", "Shift+N"],
])("%s is shown for the platform", (shortcut, mac, other) => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  expect(shortcutLabel(shortcut)).toBe(mac);
  platform.mockReturnValue("Win32");
  expect(shortcutLabel(shortcut)).toBe(other);
});

test("a character that needs Shift on some keyboards is still that character", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  // As on a Spanish keyboard, where it is Shift and 7.
  expect(pressedShortcut(new KeyboardEvent("keydown", { key: "/", shiftKey: true }))).toBe("/");
  expect(pressedShortcut(new KeyboardEvent("keydown", { key: "J", shiftKey: true }))).toBe("shift+j");
  expect(pressedShortcut(new KeyboardEvent("keydown", { key: "Enter", shiftKey: true }))).toBe("shift+enter");
  expect(pressedShortcut(new KeyboardEvent("keydown", { key: " ", shiftKey: true }))).toBe("shift+ ");
});
