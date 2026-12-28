import { useEffect, useLayoutEffect } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Main } from "./home/Main";
import { resolveLanguage } from "./i18n";
import { SettingsContext } from "./settings/context";
import { useStoredSettings } from "./settings/useStoredSettings";
import { applyTheme } from "./theme";
import { TooNew } from "./updates/TooNew";
import { UpdatesContext, useStoredUpdates } from "./updates/useUpdates";

/** Applies the settings around the main window. */
export function App() {
  const { t, i18n } = useTranslation();
  const stored = useStoredSettings();
  const { settings, failure } = stored;
  const failed = failure !== undefined;
  const updates = useStoredUpdates();

  // Only when it changes: setting it renders every text again, and settings change with each step
  // of a slider.
  const language = settings?.language;
  useEffect(() => {
    if (language) void i18n.changeLanguage(resolveLanguage(language));
  }, [language, i18n]);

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
    <UpdatesContext value={updates}>
      {failure === "too_new" ? (
        <TooNew />
      ) : (
        <SettingsContext value={stored}>
          <Main layout={settings?.layout} />
        </SettingsContext>
      )}
    </UpdatesContext>
  );
}
