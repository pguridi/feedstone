import type { TFunction } from "i18next";

/** What to call an article. */
export const articleName = (title: string, t: TFunction): string => title || t("home.untitled");
