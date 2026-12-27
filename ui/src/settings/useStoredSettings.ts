import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { Settings } from "../api";
import { useApi } from "../api/context";
import type { SettingsState } from "./context";

/** Loads the settings, and stores each change. */
export function useStoredSettings(): SettingsState & { failed: boolean } {
  const api = useApi();
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings>();
  const [failed, setFailed] = useState(false);
  const stored = useRef<Settings>(undefined);
  const saving = useRef({ count: 0, last: Promise.resolve() });

  const reload = useCallback(() => {
    api.settings().then(
      (loaded) => {
        stored.current = loaded;
        setSettings(loaded);
        setFailed(false);
      },
      () => setFailed(true),
    );
  }, [api]);
  useEffect(reload, [reload]);

  const change: SettingsState["change"] = (values) => {
    setSettings((now) => now && { ...now, ...values });
    const queue = saving.current;
    queue.count++;
    // One save at a time, in the order of the changes.
    queue.last = queue.last.then(async () => {
      try {
        // The reader stores its own settings, so they may be newer than the ones here.
        stored.current = await api.saveSettings({ ...(await api.settings()), ...values });
      } catch {
        toast.error(t("home.not_stored"), { id: "settings" });
      }
      if (--queue.count === 0) setSettings(stored.current);
    });
  };

  return { settings, failed, change, reload };
}
