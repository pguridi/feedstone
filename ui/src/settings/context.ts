import { createContext, useContext } from "react";
import type { Settings } from "../api";

export type SettingsState = {
  /** Undefined until they are loaded. */
  settings?: Settings;
  failed: boolean;
  /** Shows at once, and is then stored. */
  change: (values: Partial<Omit<Settings, "reader">>) => void;
  reload: () => void;
};

export const SettingsContext = createContext<SettingsState>({ failed: false, change: () => {}, reload: () => {} });

export const useSettings = () => useContext(SettingsContext);
