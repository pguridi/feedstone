import { screen, within } from "@testing-library/react";
import { setWide, showMain } from "../home/testing";
import type { Api } from "../api";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

/** Every language with its texts. */
export const languages = [["en", en], ["es", es], ["pt", pt]] as const;

/** The app with its Feeds screen open. Without folders or the tree of the sidebar, each feed is there once. */
export async function showFeeds(changes: Partial<Api> = {}, ...others: Parameters<typeof showMain> extends [unknown?, ...infer Rest] ? Rest : never) {
  setWide(false);
  const shown = showMain({ folders: async () => [], ...changes }, ...others);
  await shown.user.click(screen.getByRole("button", { name: i18n.t("home.views.feeds") }));
  return shown;
}

export const field = () => screen.getByRole("textbox", { name: i18n.t("feeds.address") });

export const feedRow = async (title: string) =>
  // An open menu hides the rest until it is gone.
  (await within(await screen.findByRole("main")).findByText(title)).closest<HTMLElement>("[role=treeitem]")!;

/** The button that opens the menu of a feed. */
export const options = (title: string) => screen.findByRole("button", { name: i18n.t("feeds.menu.open", { title }) });

/** What a screen reader hears about the address in the field. */
export const news = () => within(field().closest("form")!).getByRole("status");
