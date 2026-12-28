import type { Dispatch, SetStateAction } from "react";
import { useTranslation } from "react-i18next";
import type { ReadingLanguage } from "../api";
import type { Language } from "../i18n";
import { useSettings } from "./context";

/** The languages that the user changed on a screen, with what sets them. Null until then. */
export type OwnLanguages = [ReadingLanguage[] | null, Dispatch<SetStateAction<ReadingLanguage[] | null>>];

/** The languages that the user reads, or else that of the app. A change here goes to `own` and is not stored. */
export function useReadingLanguages([own, setOwn]: OwnLanguages) {
  const { i18n } = useTranslation();
  const { settings } = useSettings();
  const languages = own ?? (settings?.reading.length ? settings.reading : [i18n.language as Language]);
  return {
    languages,
    toggle: (language: ReadingLanguage) =>
      setOwn(languages.includes(language) ? languages.filter((one) => one !== language) : [...languages, language]),
  };
}
