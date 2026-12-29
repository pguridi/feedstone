import { isMac } from "./platform";

/** A key by its name in `KeyboardEvent.key`, in lower case. `mod` is Cmd on a Mac, else Ctrl. */
export type Shortcut = string;

/** The way to write a shortcut on this platform. */
export function shortcutLabel(shortcut: Shortcut): string {
  const mac = isMac();
  const names: Record<string, string> = {
    escape: "Esc", arrowup: "↑", arrowdown: "↓",
    ...(mac ? { mod: "⌘", alt: "⌥", shift: "⇧", enter: "↵" } : { mod: "Ctrl", alt: "Alt", shift: "Shift", enter: "Enter" }),
  };
  return shortcut
    .split("+")
    .map((part) => names[part] ?? part.toUpperCase())
    .join(mac ? "" : "+");
}

/** A key without upper and lower case, such as "/". Some keyboards need Shift for it. */
const isSign = (key: string) => key.length === 1 && key !== " " && key.toLowerCase() === key.toUpperCase();

/** The shortcut that was pressed, or null when it has a modifier that no shortcut uses. */
export function pressedShortcut(event: Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "metaKey" | "shiftKey">): Shortcut | null {
  const [mod, other] = isMac() ? [event.metaKey, event.ctrlKey] : [event.ctrlKey, event.metaKey];
  if (event.altKey || other) return null;
  return (mod ? "mod+" : "") + (event.shiftKey && !isSign(event.key) ? "shift+" : "") + event.key.toLowerCase();
}

/** The shortcut that a key press means for the app. Null when something else has used it or needs it. */
export function shortcutFor(event: KeyboardEvent): Shortcut | null {
  // A panel or menu that closes with Escape has already handled it.
  if (event.defaultPrevented || event.isComposing) return null;
  const shortcut = pressedShortcut(event);
  return shortcut && !belongsToFocus(event.target, shortcut) ? shortcut : null;
}

/** Whether a key pressed here belongs to what has the focus, such as a field, a menu or a button. */
export function belongsToFocus(target: EventTarget | null, shortcut: Shortcut): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest("[role=dialog], [role=menu], [role=listbox]")) return true;
  if (target.closest("input, textarea, select, [contenteditable]:not([contenteditable=false])")) {
    // Cmd and Ctrl type nothing, but with some keys they edit: undo, cut, copy, paste, select all.
    return !shortcut.startsWith("mod+") || /^mod\+(shift\+)?[acvxyz]$/.test(shortcut);
  }
  return shortcut === "enter" && target.closest("button, a, summary, [role=button]") !== null;
}
