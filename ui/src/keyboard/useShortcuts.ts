import { useEffect, useEffectEvent } from "react";
import type { Commands } from "../commands/commands";
import { belongsToFocus, pressedShortcut } from "./shortcuts";

/** The key that opens the menu, where every other one can be looked up. */
export const MENU_KEY = "mod+k";

/** Runs commands by their keys, wherever the focus is. */
export function useShortcuts(commands: Commands, openMenu: () => void) {
  const press = useEffectEvent((event: KeyboardEvent) => {
    // A panel or menu that closes with Escape has already handled it.
    if (event.defaultPrevented || event.isComposing) return;
    const shortcut = pressedShortcut(event);
    if (!shortcut || belongsToFocus(event.target, shortcut)) return;
    if (shortcut === MENU_KEY) {
      event.preventDefault();
      openMenu();
      return;
    }
    const command = Object.values(commands).find(({ keys }) => keys.includes(shortcut));
    if (!command?.enabled) return;
    if (command.onArticle && event.target instanceof Element && event.target.closest("[role=tree]")) return;
    event.preventDefault();
    if (command.repeats || !event.repeat) command.run();
  });

  useEffect(() => {
    const listener = (event: KeyboardEvent) => press(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);
}
