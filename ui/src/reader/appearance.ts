import type { CSSProperties } from "react";
import type { Settings } from "@/api";
import type { Surface } from "@/components/surface";

export type Reading = Settings["reader"];

/** The same as in Rust. Used when the settings cannot be read. */
export const defaultReading: Reading = {
  font: "serif", size: 18, width: 66, spacing: 1.6, background: "auto",
};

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
  | "accent" | "accent-foreground" | "destructive"
  | "removed" | "removed-soft" | "added" | "added-soft";

/** Theme colours to replace inside the reader. "auto" keeps the ones of the app. */
export const palettes: Record<Exclude<Reading["background"], "auto">, Record<`--${Token}`, string>> = {
  white: {
    "--background": "#fff", "--foreground": "#1c232b", "--muted": "#f3f5f7", "--muted-foreground": "#5f6b77",
    "--border": "#e2e7eb", "--input": "#e2e7eb", "--ring": "#2f4bc7",
    "--primary": "#2f4bc7", "--primary-foreground": "#fff", "--secondary": "#f3f5f7", "--secondary-foreground": "#1c232b",
    "--accent": "#e8ecfb", "--accent-foreground": "#1c232b", "--destructive": "#b3261e",
    "--removed": "#8f1d14", "--removed-soft": "#fbe9e7", "--added": "#0b5d34", "--added-soft": "#e0f3e8",
  },
  sepia: {
    "--background": "#f0e6d2", "--foreground": "#43382a", "--muted": "#e7dbc3", "--muted-foreground": "#695943",
    "--border": "#d9cbaf", "--input": "#d9cbaf", "--ring": "#2f4bc7",
    "--primary": "#2f4bc7", "--primary-foreground": "#fff", "--secondary": "#e7dbc3", "--secondary-foreground": "#43382a",
    "--accent": "#e2d4b8", "--accent-foreground": "#43382a", "--destructive": "#b3261e",
    "--removed": "#861a10", "--removed-soft": "#eccfbd", "--added": "#1a4e2d", "--added-soft": "#d3dfbb",
  },
  night: {
    "--background": "#14181d", "--foreground": "#cfd6dd", "--muted": "#1e242b", "--muted-foreground": "#95a1ad",
    "--border": "#2b323b", "--input": "#2b323b", "--ring": "#93a6ff",
    "--primary": "#93a6ff", "--primary-foreground": "#141a33", "--secondary": "#2b323b", "--secondary-foreground": "#cfd6dd",
    "--accent": "#28335a", "--accent-foreground": "#e4e9ee", "--destructive": "#ff8a80",
    "--removed": "#ffb4ab", "--removed-soft": "#42211f", "--added": "#93e0b3", "--added-soft": "#153325",
  },
};

const surfaceOf = (background: keyof typeof palettes): Surface => ({
  // With `dark`, shared components use their dark variants too.
  className: background === "night" ? "dark" : undefined,
  style: {
    ...palettes[background],
    "--popover": "var(--background)",
    "--popover-foreground": "var(--foreground)",
    colorScheme: background === "night" ? "dark" : "light",
  } as CSSProperties,
});

/** What gives the reader, and all that opens from it, its colours. */
export const surfaces: Record<Reading["background"], Surface> = {
  auto: {}, white: surfaceOf("white"), sepia: surfaceOf("sepia"), night: surfaceOf("night"),
};

export const textStyle = ({ font, size, width, spacing }: Reading): CSSProperties => ({
  fontFamily: fonts[font],
  fontSize: size,
  maxWidth: `${width}ch`,
  lineHeight: spacing,
});
