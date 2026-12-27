import type { Settings } from "./api";

/** Shows a theme. "auto" follows the system until the returned function is called. */
export function applyTheme(theme: Settings["theme"]): () => void {
  const system = matchMedia("(prefers-color-scheme: dark)");
  const update = () =>
    document.documentElement.classList.toggle(
      "dark",
      theme === "auto" ? system.matches : theme === "dark",
    );
  update();
  if (theme !== "auto") return () => {};
  system.addEventListener("change", update);
  return () => system.removeEventListener("change", update);
}
