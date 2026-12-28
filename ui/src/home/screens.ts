import type { ListId } from "../api";
import type { View } from "./useArticles";

export type Screen = "home" | "saved" | "search" | "discover" | "feeds" | "settings";

/** The list of a folder or a feed, with the name that it had when it was opened: it can be renamed since. */
export type OpenList = { list: ListId; name: string };

/** The screens in the order of the sidebar, with the text key of their name. */
export const screenNames = {
  home: "home.title",
  saved: "home.views.saved",
  search: "home.views.search",
  discover: "discover.title",
  feeds: "home.views.feeds",
  settings: "home.views.settings",
} as const satisfies Record<Screen, string>;

/** The list of articles that a screen shows, or null when it shows something else. */
export function viewOf(screen: Screen | OpenList): View | null {
  if (typeof screen === "object") return screen.list;
  return screen === "discover" || screen === "feeds" || screen === "settings" ? null : screen;
}
