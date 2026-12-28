import { cached } from "@/home/time";

const units = new Map<string, Intl.NumberFormat>();
const lists = new Map<string, Intl.ListFormat>();

/** As on a clock: "12:34", or "1:02:03". */
export function clockTime(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  const two = (value: number) => String(value).padStart(2, "0");
  const [hours, minutes] = [Math.floor(whole / 3600), Math.floor(whole / 60) % 60];
  return hours > 0 ? `${hours}:${two(minutes)}:${two(whole % 60)}` : `${minutes}:${two(whole % 60)}`;
}

type Part = [value: number, unit: "hour" | "minute" | "second"];

function inWords(parts: Part[], language: string, unitDisplay: "long" | "short"): string {
  const shown = parts.filter(([value]) => value > 0);
  const words = (shown.length > 0 ? shown : parts.slice(-1)).map(([value, unit]) =>
    cached(units, `${language} ${unit} ${unitDisplay}`, () =>
      new Intl.NumberFormat(language, { style: "unit", unit, unitDisplay }),
    ).format(value));
  return cached(lists, language, () => new Intl.ListFormat(language, { type: "unit", style: "narrow" })).format(words);
}

/** For a screen reader: "12 minutes 34 seconds". */
export function spokenTime(seconds: number, language: string): string {
  const whole = Math.max(0, Math.floor(seconds));
  return inWords([[Math.floor(whole / 3600), "hour"], [Math.floor(whole / 60) % 60, "minute"], [whole % 60, "second"]], language, "long");
}

/** About how long something is: "1 hr 2 min". */
export function roughTime(seconds: number, language: string): string {
  const minutes = Math.max(1, Math.round(seconds / 60));
  return inWords([[Math.floor(minutes / 60), "hour"], [minutes % 60, "minute"]], language, "short");
}
