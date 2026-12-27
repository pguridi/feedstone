import { useEffect, useRef, useState } from "react";
import { useApi } from "@/api/context";
import { defaultReading, type Reading } from "./appearance";

/** The reading settings, undefined until they are known. A change shows at once and is then saved. */
export function useReading() {
  const api = useApi();
  const [reading, setReading] = useState<Reading>();
  const [failed, setFailed] = useState(false);
  /** Only what changed: the rest is not ours to overwrite, and may not be known. */
  const unsaved = useRef<Partial<Reading>>(null);
  const saving = useRef(false);

  useEffect(() => {
    api.settings().then(({ reader }) => setReading(reader), () => setReading(defaultReading));
  }, [api]);

  /** One save at a time. Moving a slider makes many changes, and only the last one matters. */
  async function save() {
    if (saving.current) return;
    saving.current = true;
    let ok = true;
    while (ok && unsaved.current) {
      const changes = unsaved.current;
      try {
        // Read them again, because the others may have changed since.
        const stored = await api.settings();
        const saved = await api.saveSettings({ ...stored, reader: { ...stored.reader, ...changes } });
        if (unsaved.current === changes) {
          unsaved.current = null;
          setReading(saved.reader);
        }
      } catch {
        // They stay, to be saved with the next change. If there is one already, try again now.
        ok = unsaved.current !== changes;
      }
    }
    saving.current = false;
    setFailed(!ok);
  }

  function change(values: Partial<Reading>) {
    setReading((before) => ({ ...(before ?? defaultReading), ...values }));
    unsaved.current = { ...unsaved.current, ...values };
    void save();
  }

  return { reading, change, failed };
}
