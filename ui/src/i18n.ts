import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import type { Settings } from "./api";
import en from "./locales/en.json";
import es from "./locales/es.json";
import pt from "./locales/pt.json";

// To add a language, add its file here, and its code to `Settings` and
// `menu.rs` in Rust and to Info.plist.
export const languages = { en, es, pt };
export type Language = keyof typeof languages;
export const languageIds = Object.keys(languages) as Language[];

declare module "i18next" {
  interface CustomTypeOptions {
    resources: { translation: typeof en };
  }
}

/** The language to show: the one from settings or, with "auto", the first system language we have. */
export function resolveLanguage(
  setting: Settings["language"],
  system: readonly string[] = navigator.languages,
): Language {
  if (setting !== "auto") return setting;
  const bases = system.map((tag) => tag.toLowerCase().split("-")[0]!);
  return bases.find((base): base is Language => Object.hasOwn(languages, base)) ?? "en";
}

i18n.on("languageChanged", (language) => {
  document.documentElement.lang = language;
});

void i18n.use(initReactI18next).init({
  resources: Object.fromEntries(
    Object.entries(languages).map(([language, translation]) => [language, { translation }]),
  ),
  lng: resolveLanguage("auto"),
  fallbackLng: "en",
  // React already escapes text.
  interpolation: { escapeValue: false },
});

export default i18n;
