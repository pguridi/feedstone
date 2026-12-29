import { useEffect, useLayoutEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Main } from "./home/Main";
import { Message } from "./home/Message";
import { useStable } from "./hooks/useStable";
import { resolveLanguage } from "./i18n";
import { SettingsContext } from "./settings/context";
import { useStoredSettings } from "./settings/useStoredSettings";
import { applyTheme } from "./theme";
import { TooNew } from "./updates/TooNew";
import { UpdatesContext, useStoredUpdates } from "./updates/useUpdates";

/** How long the settings may take, in milliseconds, before the window says why it is empty. */
const patience = 1000;

/** Applies the settings around the main window. */
export function App() {
  const { t, i18n } = useTranslation();
  const stored = useStoredSettings();
  const { settings, failure } = stored;
  // Then the whole window says so, instead of a message.
  const isTooNew = failure === "too_new";
  const updates = useStoredUpdates();
  /**
   * As they were stored at the start, or null when that failed: then nothing replaces them. Each save gives a new list, and the
   * window has to render for none.
   */
  const [closedFolders, setClosedFolders] = useState<string[] | null>();
  if (closedFolders === undefined && (settings || failure)) setClosedFolders(settings ? settings.closed_folders : null);
  const keepClosed = useStable((ids: string[]) => stored.change({ closed_folders: ids }));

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
    if (failure && !isTooNew) toast.error(t("home.settings_failed"), { id: "settings" });
  }, [failure, isTooNew, t]);

  // Without settings the defaults do. Before they arrive, the layout is not known.
  if (!settings && !failure) return <Preparing />;
  return (
    <UpdatesContext value={updates}>
      {isTooNew ? (
        <TooNew />
      ) : (
        <SettingsContext value={stored}>
          <Main
            layout={settings?.layout}
            hasPictures={settings?.list_pictures}
            interval={stored.storedInterval}
            closedFolders={closedFolders ?? undefined}
            onClosedFolders={closedFolders ? keepClosed : undefined}
          />
        </SettingsContext>
      )}
    </UpdatesContext>
  );
}

/** After an update, a large library can take a while to change. Until it is clear that it does, the window stays empty. */
function Preparing() {
  const { t } = useTranslation();
  const [isSlow, setIsSlow] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setIsSlow(true), patience);
    return () => clearTimeout(timer);
  }, []);
  if (!isSlow) return null;
  return (
    <main className="h-screen">
      <Message title={t("preparing.title")} text={t("preparing.text")} isStatus />
    </main>
  );
}
