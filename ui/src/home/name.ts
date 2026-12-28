import type { TFunction } from "i18next";

/** What to call an article. `title` is its title or, without one, its first words. */
export const articleName = (title: string, t: TFunction): string => title || t("home.untitled");
