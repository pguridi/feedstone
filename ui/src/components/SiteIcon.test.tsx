import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { hueOf, letterOf } from "./letter";
import { retryMissing } from "./missing";
import { SiteIcon } from "./SiteIcon";

afterEach(retryMissing);

const file = "a".repeat(64);
const tile = () => document.querySelector<HTMLElement>("[data-icon]")!;
const letter = () => document.querySelector("[data-letter]");
const picture = () => document.querySelector("img");

test.each([
  ["Órbita Baixa", "Ó"], ["o\u0301rbita", "Ó"], ["4chan", "4"], ["«Le Monde»", "L"], ["🧪 Beaker", "B"], ["日本", "日"],
  ["مجلة", "م"], ["ßeta", "ß"], ["🧪", null], ["", null],
])("the letter of %j is %j", (name, expected) => {
  expect(letterOf(name)).toBe(expected);
  render(<SiteIcon file={null} name={name} size={16} />);
  expect(letter()).toHaveAttribute("data-letter", expected ?? "");
  // Or it would be copied together with an article.
  expect(tile()).toHaveTextContent("");
  // The sign of feeds.
  expect(tile().querySelector("svg") !== null).toBe(expected === null);
});

test("the same name always has the same colour, however it is written, and others have others", () => {
  expect(hueOf("o\u0301rbita")).toBe(hueOf("órbita"));
  const hues = ["Query Plan", "Desk Software", "El Faro Técnico", "دفتر البرمجة", "", "4chan"].map(hueOf);
  expect(new Set(hues).size).toBe(hues.length);
  for (const hue of hues) expect(hue).toBeOneOf(Array.from({ length: 360 }, (_, i) => i));
});

/** WCAG luminance of a colour in HSL. */
function luminance(hue: number, saturation: number, lightness: number) {
  const channel = (n: number) => {
    const k = (n + hue / 30) % 12;
    const c = lightness - saturation * Math.min(lightness, 1 - lightness) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(4);
}

test.each(["", "dark:"])("each letter can be read on its ground (%j)", (theme) => {
  render(<SiteIcon file={null} name="A" size={16} />);
  const colour = (part: "bg" | "text") => {
    const own = [...tile().classList].find((name) => name.startsWith(`${theme}${part}-[hsl(`))!;
    return /_(\d+)%_(\d+)%/.exec(own)!.slice(1).map((value) => Number(value) / 100) as [number, number];
  };
  for (let hue = 0; hue < 360; hue++) {
    const [dark, light] = [luminance(hue, ...colour("bg")), luminance(hue, ...colour("text"))].sort((a, b) => a - b);
    expect((light! + 0.05) / (dark! + 0.05), `hue ${hue}`).toBeGreaterThanOrEqual(4.5);
  }
});

test("a picture stands on white in both themes, whole, and is decoration", () => {
  render(<SiteIcon file={file} name="Query Plan" size={16} />);
  expect(tile()).toHaveClass("bg-white");
  expect(tile()).toHaveAttribute("aria-hidden", "true");
  // Not stretched, not cut, and not blown up when it has only 16 pixels.
  expect(picture()).toHaveClass("object-scale-down");
  expect(picture()).toHaveAttribute("alt", "");
  expect(screen.queryByRole("img")).toBeNull();
  expect(letter()).toBeNull();
});

test("the place is as large with a picture as with a letter", () => {
  const { rerender } = render(<SiteIcon file={null} name="A" size={32} />);
  const size = [...tile().classList].filter((name) => /^(size|shrink|rounded)-/.test(name));
  expect(size).toContain("size-8");
  rerender(<SiteIcon file={file} name="A" size={32} />);
  expect(tile()).toHaveClass(...size);
});

test("a file that fails gives way to the letter, and another file is tried", () => {
  const { rerender } = render(<SiteIcon file={file} name="Query Plan" size={16} />);
  fireEvent.error(picture()!);
  expect(picture()).toBeNull();
  expect(letter()).toHaveAttribute("data-letter", "Q");
  rerender(<SiteIcon file={"b".repeat(64)} name="Query Plan" size={16} />);
  expect(picture()).toBeInTheDocument();
});
