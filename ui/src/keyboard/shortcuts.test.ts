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
])("%s is shown for the platform", (shortcut, mac, other) => {
  expect(shortcutLabel(shortcut, true)).toBe(mac);
  expect(shortcutLabel(shortcut, false)).toBe(other);
});
