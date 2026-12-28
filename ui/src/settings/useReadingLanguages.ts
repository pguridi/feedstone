import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { ReadingLanguage } from "../api";
import type { Language } from "../i18n";
import { useSettings } from "./context";

/** The languages that the user reads, or else that of the app. A change here is not stored. */
export function useReadingLanguages() {
  const { i18n } = useTranslation();
  const { settings } = useSettings();
  /** Null until the user changes them. */
  const [own, setOwn] = useState<ReadingLanguage[] | null>(null);
  const languages = own ?? (settings?.reading.length ? settings.reading : [i18n.language as Language]);
  return {
    languages,
    toggle: (language: ReadingLanguage) =>
      setOwn(languages.includes(language) ? languages.filter((one) => one !== language) : [...languages, language]),
  };
}
