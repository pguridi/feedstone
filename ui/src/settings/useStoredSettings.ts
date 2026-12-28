import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ErrorCode, Interval, Settings } from "../api";
import { useApi } from "../api/context";
import { defaultReading } from "../reader/appearance";
import type { SettingsChange, SettingsState } from "./context";

const withChange = (settings: Settings, change: SettingsChange): Settings => ({
  ...settings,
  ...change,
  reader: { ...settings.reader, ...change.reader },
});

/** Loads the settings, and stores every change to them: those of the app and those of the reader. */
export function useStoredSettings(): SettingsState & {
  failure?: ErrorCode;
  /** The interval of the app, once it is stored. */
  storedInterval?: Interval;
} {
  const api = useApi();
  const { t } = useTranslation();
  const [stored, setStored] = useState<Settings>();
  const [failure, setFailure] = useState<ErrorCode>();
  const [readingFailed, setReadingFailed] = useState(false);
  /** Shown over what is stored. */
  const [unsaved, setUnsaved] = useState<SettingsChange>({});
  const queue = useRef({ unsaved: {} as SettingsChange, hasNew: false, isSaving: false });

  const reload = useCallback(
    () =>
      api.settings().then(
        (loaded) => {
          setStored(loaded);
          setFailure(undefined);
        },
        setFailure,
      ),
    [api],
  );
  useEffect(() => void reload(), [reload]);

  /** One save at a time. Moving a slider makes many changes, and only the last one matters. */
  async function save() {
    const { current } = queue;
    if (current.isSaving) return;
    current.isSaving = true;
    while (current.hasNew) {
      current.hasNew = false;
      const change = current.unsaved;
      try {
        const next = await api.saveSettings(withChange(await api.settings(), change));
        if (!current.hasNew) current.unsaved = {};
        setStored(next);
        setFailure(undefined);
        setReadingFailed(false);
      } catch {
        // What came meanwhile is saved together with this.
        if (current.hasNew) continue;
        // A choice goes back. A reading change stays on the page, for the next save.
        const { reader, ...choices } = change;
        current.unsaved = reader ? { reader } : {};
        setReadingFailed(reader !== undefined);
        if (Object.keys(choices).length > 0) toast.error(t("home.not_stored"), { id: "settings" });
      }
      setUnsaved(current.unsaved);
    }
    current.isSaving = false;
  }

  const change: SettingsState["change"] = (values) => {
    const { current } = queue;
    const reader = values.reader && { ...current.unsaved.reader, ...values.reader };
    current.unsaved = { ...current.unsaved, ...values, ...(reader && { reader }) };
    current.hasNew = true;
    setUnsaved(current.unsaved);
    void save();
  };

  const settings = useMemo(() => stored && withChange(stored, unsaved), [stored, unsaved]);
  const reading = settings?.reader ?? (failure ? { ...defaultReading, ...unsaved.reader } : undefined);
  return { settings, storedInterval: stored?.interval, reading, readingFailed, failure, change, reload };
}
