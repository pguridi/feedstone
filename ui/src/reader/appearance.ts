import type { CSSProperties } from "react";
import type { Settings } from "@/api";

export type Reading = Settings["reader"];

/** The same as in Rust. Used when the settings cannot be read. */
export const defaultReading: Reading = {
  font: "serif", size: 18, width: 66, spacing: 1.6, background: "auto",
};

/** On macOS: New York, Charter, San Francisco and SF Mono. */
export const fonts: Record<Reading["font"], string> = {
  serif: 'ui-serif, "New York", Georgia, serif',
  serif_alt: 'Charter, "Bitstream Charter", Cambria, Georgia, serif',
  sans: '-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif',
  mono: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
};

/** Theme colours to replace inside the reader. "auto" keeps the ones of the app. */
export const palettes: Record<Exclude<Reading["background"], "auto">, Record<string, string>> = {
  white: {
    "--background": "#fff", "--foreground": "#1c232b", "--muted": "#f3f5f7", "--muted-foreground": "#5f6b77",
    "--border": "#e2e7eb", "--primary": "#2f4bc7", "--ring": "#2f4bc7",
    "--accent": "#e8ecfb", "--accent-foreground": "#1c232b",
  },
  sepia: {
    "--background": "#f0e6d2", "--foreground": "#43382a", "--muted": "#e7dbc3", "--muted-foreground": "#695943",
    "--border": "#d9cbaf", "--primary": "#2f4bc7", "--ring": "#2f4bc7",
    "--accent": "#dfd0b2", "--accent-foreground": "#43382a",
  },
  night: {
    "--background": "#14181d", "--foreground": "#cfd6dd", "--muted": "#1e242b", "--muted-foreground": "#95a1ad",
    "--border": "#2b323b", "--primary": "#93a6ff", "--ring": "#93a6ff",
    "--accent": "#28335a", "--accent-foreground": "#e4e9ee",
  },
};

export const surfaceStyle = ({ background }: Reading): CSSProperties =>
  background === "auto"
    ? {}
    : { ...palettes[background], colorScheme: background === "night" ? "dark" : "light" };

export const textStyle = ({ font, size, width, spacing }: Reading): CSSProperties => ({
  fontFamily: fonts[font],
  fontSize: size,
  maxWidth: `${width}ch`,
  lineHeight: spacing,
});
