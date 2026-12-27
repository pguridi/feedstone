import { useEffect, useLayoutEffect } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Main } from "./home/Main";
import { resolveLanguage } from "./i18n";
import { SettingsContext } from "./settings/context";
import { useStoredSettings } from "./settings/useStoredSettings";
import { applyTheme } from "./theme";

/** Applies the settings around the main window. */
export function App() {
  const { t, i18n } = useTranslation();
  const stored = useStoredSettings();
  const { settings, failed } = stored;

  useEffect(() => {
    if (settings) void i18n.changeLanguage(resolveLanguage(settings.language));
  }, [settings, i18n]);

  // Before the first paint, so that a dark system does not flash white.
  const theme = settings?.theme ?? "auto";
  useLayoutEffect(() => applyTheme(theme), [theme]);

  // After the window is there, because it shows the messages.
  useEffect(() => {
    if (failed) toast.error(t("home.settings_failed"), { id: "settings" });
  }, [failed, t]);

  // Without settings the defaults do. Before they arrive, the layout is not known.
  if (!settings && !failed) return null;
  return (
    <SettingsContext value={stored}>
      <Main layout={settings?.layout} />
    </SettingsContext>
  );
}
