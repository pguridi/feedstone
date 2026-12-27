import type { CSSProperties } from "react";
import type { Settings } from "@/api";

export type Reading = Settings["reader"];

/** The same as in Rust. Used when the settings cannot be read. */
export const defaultReading: Reading = {
  font: "serif", size: 18, width: 66, spacing: 1.6, background: "auto",
};

/** There the fonts are known by name: New York, Charter, San Francisco and SF Mono. */
export const isMac = () => navigator.platform.startsWith("Mac");

export const fonts: Record<Reading["font"], string> = {
  serif: 'ui-serif, "New York", Georgia, serif',
  serif_alt: 'Charter, "Bitstream Charter", Cambria, Georgia, serif',
  sans: '-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif',
  mono: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
};

/** The theme colours that the reader and its buttons use. */
type Token =
  | "background" | "foreground" | "muted" | "muted-foreground" | "border" | "input" | "ring"
  | "primary" | "primary-foreground" | "secondary" | "secondary-foreground"
  | "accent" | "accent-foreground" | "destructive";

/** Theme colours to replace inside the reader. "auto" keeps the ones of the app. */
export const palettes: Record<Exclude<Reading["background"], "auto">, Record<`--${Token}`, string>> = {
  white: {
    "--background": "#fff", "--foreground": "#1c232b", "--muted": "#f3f5f7", "--muted-foreground": "#5f6b77",
    "--border": "#e2e7eb", "--input": "#e2e7eb", "--ring": "#2f4bc7",
    "--primary": "#2f4bc7", "--primary-foreground": "#fff", "--secondary": "#f3f5f7", "--secondary-foreground": "#1c232b",
    "--accent": "#e8ecfb", "--accent-foreground": "#1c232b", "--destructive": "#b3261e",
  },
  sepia: {
    "--background": "#f0e6d2", "--foreground": "#43382a", "--muted": "#e7dbc3", "--muted-foreground": "#695943",
    "--border": "#d9cbaf", "--input": "#d9cbaf", "--ring": "#2f4bc7",
    "--primary": "#2f4bc7", "--primary-foreground": "#fff", "--secondary": "#e7dbc3", "--secondary-foreground": "#43382a",
    "--accent": "#dfd0b2", "--accent-foreground": "#43382a", "--destructive": "#b3261e",
  },
  night: {
    "--background": "#14181d", "--foreground": "#cfd6dd", "--muted": "#1e242b", "--muted-foreground": "#95a1ad",
    "--border": "#2b323b", "--input": "#2b323b", "--ring": "#93a6ff",
    "--primary": "#93a6ff", "--primary-foreground": "#141a33", "--secondary": "#2b323b", "--secondary-foreground": "#cfd6dd",
    "--accent": "#28335a", "--accent-foreground": "#e4e9ee", "--destructive": "#ff8a80",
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
