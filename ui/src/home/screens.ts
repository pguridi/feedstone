export type Screen = "home" | "saved" | "feeds" | "settings";

/** The screens in the order of the sidebar, with the text key of their name. */
export const screenNames = {
  home: "home.title",
  saved: "home.views.saved",
  feeds: "home.views.feeds",
  settings: "home.views.settings",
} as const satisfies Record<Screen, string>;
