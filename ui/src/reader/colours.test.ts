import { readFileSync } from "node:fs";
import { describe, expect, test } from "vitest";
import { palettes } from "./appearance";

const css = readFileSync("src/index.css", "utf8").replaceAll("\r", "");

/** The colours of a rule in index.css. */
const coloursOf = (selector: string) =>
  Object.fromEntries([...css.split(`\n${selector} {`)[1]!.split("}")[0]!.matchAll(/(--[\w-]+): (#\w+);/g)].map(([, name, value]) => [name!, value!]));

function luminance(hex: string) {
  const full = hex.length === 4 ? hex.replace(/\w/g, "$&$&") : hex;
  const [r, g, b] = [1, 3, 5].map((at) => {
    const part = parseInt(full.slice(at, at + 2), 16) / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(one: string, other: string) {
  const [dark, light] = [luminance(one), luminance(other)].sort((a, b) => a - b);
  return (light! + 0.05) / (dark! + 0.05);
}

describe.each<[string, Record<string, string>]>([
  ["light", coloursOf(":root")], ["dark", coloursOf(".dark")], ...Object.entries(palettes),
])("in the theme %s", (_name, colours) => {
  test.each([
    ["--removed", "--removed-soft"], ["--added", "--added-soft"], ["--primary", "--background"],
    ["--muted-foreground", "--background"], ["--muted-foreground", "--muted"], ["--foreground", "--muted"],
    // The notes of the item that is chosen in a menu.
    ["--muted-foreground", "--accent"],
  ])("%s can be read on %s", (text, ground) => {
    expect(colours).toHaveProperty(text);
    expect(colours).toHaveProperty(ground);
    expect(contrast(colours[text]!, colours[ground]!)).toBeGreaterThanOrEqual(4.5);
  });
});
