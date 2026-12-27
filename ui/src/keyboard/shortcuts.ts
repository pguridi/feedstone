const isApple = /^(Mac|iP)/.test(navigator.platform);

/** A key by its name in `KeyboardEvent.key`, in lower case. `mod` is Cmd on Apple systems, else Ctrl. */
export type Shortcut = string;

/** The way to write a shortcut on this platform. */
export function shortcutLabel(shortcut: Shortcut, apple = isApple): string {
  const names: Record<string, string> = apple
    ? { mod: "⌘", enter: "↵", escape: "Esc" }
    : { mod: "Ctrl", enter: "Enter", escape: "Esc" };
  return shortcut
    .split("+")
    .map((part) => names[part] ?? part.toUpperCase())
    .join(apple ? "" : "+");
}

/** The shortcut that was pressed, or null when it has a modifier that no shortcut uses. */
export function pressedShortcut(event: KeyboardEvent): Shortcut | null {
  const mod = isApple ? event.metaKey : event.ctrlKey;
  const other = isApple ? event.ctrlKey : event.metaKey;
  if (event.altKey || other) return null;
  return (mod ? "mod+" : "") + event.key.toLowerCase();
}

/** Whether a key pressed here belongs to what has the focus, such as a field, a menu or a button. */
export function belongsToFocus(target: EventTarget | null, shortcut: Shortcut): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest("[role=dialog], [role=menu], [role=listbox]")) return true;
  // Cmd and Ctrl do not type anything.
  if (shortcut.startsWith("mod+")) return false;
  if (target.closest("input, textarea, select, [contenteditable]:not([contenteditable=false])")) return true;
  return shortcut === "enter" && target.closest("button, a, summary, [role=button]") !== null;
}
