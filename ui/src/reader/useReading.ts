import { useEffect, useRef, useState } from "react";
import { useApi } from "@/api/context";
import { defaultReading, type Reading } from "./appearance";

/** The reading settings, undefined until they are known. A change shows at once and is then saved. */
export function useReading() {
  const api = useApi();
  const [reading, setReading] = useState<Reading>();
  const [failed, setFailed] = useState(false);
  const unsaved = useRef<Reading>(null);
  const saving = useRef(false);

  useEffect(() => {
    api.settings().then(({ reader }) => setReading(reader), () => setReading(defaultReading));
  }, [api]);

  /** One save at a time. Moving a slider makes many changes, and only the last one matters. */
  async function save() {
    if (saving.current) return;
    saving.current = true;
    let ok = true;
    while (unsaved.current) {
      const reader = unsaved.current;
      unsaved.current = null;
      try {
        // Read them again, because the others may have changed since.
        await api.saveSettings({ ...(await api.settings()), reader });
        ok = true;
      } catch {
        ok = false;
      }
    }
    saving.current = false;
    setFailed(!ok);
  }

  function change(values: Partial<Reading>) {
    const next = { ...(reading ?? defaultReading), ...values };
    setReading(next);
    unsaved.current = next;
    void save();
  }

  return { reading, change, failed };
}
