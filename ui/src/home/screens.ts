import type { View } from "./useArticles";

export type Screen = "home" | "saved" | "feeds" | "settings";

/** The screens in the order of the sidebar, with the text key of their name. */
export const screenNames = {
  home: "home.title",
  saved: "home.views.saved",
  feeds: "home.views.feeds",
  settings: "home.views.settings",
} as const satisfies Record<Screen, string>;

/** The list of articles that a screen shows, or null when it shows something else. */
export const viewOf = (screen: Screen): View | null =>
  screen === "home" || screen === "saved" ? screen : null;
