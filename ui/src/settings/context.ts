import { createContext, useContext } from "react";
import type { Settings } from "../api";

export type SettingsState = {
  /** Undefined when they could not be loaded. */
  settings?: Settings;
  /** Shows at once, and is then stored. */
  change: (values: Partial<Omit<Settings, "reader">>) => void;
  reload: () => void;
};

export const SettingsContext = createContext<SettingsState>({ change: () => {}, reload: () => {} });

export const useSettings = () => useContext(SettingsContext);
