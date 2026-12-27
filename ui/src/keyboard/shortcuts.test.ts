import { expect, test } from "vitest";
import { shortcutLabel } from "./shortcuts";

test.each([
  ["j", "J", "J"],
  ["mod+k", "⌘K", "Ctrl+K"],
  ["enter", "↵", "Enter"],
  ["escape", "Esc", "Esc"],
])("%s is shown for the platform", (shortcut, mac, other) => {
  expect(shortcutLabel(shortcut, true)).toBe(mac);
  expect(shortcutLabel(shortcut, false)).toBe(other);
});
