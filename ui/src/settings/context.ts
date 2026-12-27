import { createContext, useContext } from "react";
import type { Settings } from "../api";
import { defaultReading, type Reading } from "../reader/appearance";

/** Only what changed: the rest may have changed elsewhere, or not be known. */
export type SettingsChange = Partial<Omit<Settings, "reader">> & { reader?: Partial<Reading> };

export type SettingsState = {
  /** Undefined when they could not be loaded. */
  settings?: Settings;
  /** How to show articles. Undefined until it is known, and the defaults when it cannot be. */
  reading?: Reading;
  /** A reading change could not be stored. It still shows, and is stored with the next change. */
  readingFailed: boolean;
  /** Shows at once, and is then stored. */
  change: (change: SettingsChange) => void;
  /** Resolves when it has ended, well or not. */
  reload: () => Promise<void>;
};

export const SettingsContext = createContext<SettingsState>({
  reading: defaultReading,
  readingFailed: false,
  change: () => {},
  reload: async () => {},
});

export const useSettings = () => useContext(SettingsContext);
