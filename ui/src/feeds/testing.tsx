import { screen, within } from "@testing-library/react";
import { showMain } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

/** Every language with its texts. */
export const languages = [["en", en], ["es", es], ["pt", pt]] as const;

/** The app with its Feeds screen open. */
export async function showFeeds(...args: Parameters<typeof showMain>) {
  const shown = showMain(...args);
  await shown.user.click(screen.getByRole("button", { name: i18n.t("home.views.feeds") }));
  return shown;
}

export const field = () => screen.getByRole("textbox", { name: i18n.t("feeds.address") });

export const feedRow = async (title: string) =>
  // An open menu hides the rest until it is gone.
  (await within(await screen.findByRole("main")).findByText(title)).closest("li")!;

/** The button that opens the menu of a feed. */
export const options = (title: string) => screen.findByRole("button", { name: i18n.t("feeds.menu.open", { title }) });

/** What a screen reader hears about the address in the field. */
export const news = () => within(field().closest("form")!).getByRole("status");
