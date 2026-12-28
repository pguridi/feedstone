const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const relative = new Map<string, Intl.RelativeTimeFormat>();
const absolute = new Map<string, Intl.DateTimeFormat>();

/** Making a formatter is slow, and a list needs one for every row, a player one for every second. */
export function cached<T>(formats: Map<string, T>, key: string, make: () => T): T {
  let format = formats.get(key);
  if (!format) formats.set(key, (format = make()));
  return format;
}

/** A day and month, with the year when it is another one than now. Empty when the date is unusable. */
export function dayOf(date: string, language: string, month: "short" | "long" = "long", now = Date.now()): string {
  const then = Date.parse(date);
  if (Number.isNaN(then)) return "";
  const year = new Date(then).getFullYear() === new Date(now).getFullYear() ? undefined : "numeric";
  return cached(absolute, `${language} ${month} ${year}`, () =>
    new Intl.DateTimeFormat(language, { month, day: "numeric", year }),
  ).format(then);
}

/** How long ago something was published, or its date after a week. Empty when the date is unusable. */
export function timeAgo(date: string, now: number, language: string): string {
  const then = Date.parse(date);
  if (Number.isNaN(then)) return "";
  const age = Math.max(0, now - then);
  if (age >= 7 * DAY) return dayOf(date, language, "short", now);
  const format = cached(relative, language, () =>
    new Intl.RelativeTimeFormat(language, { style: "narrow", numeric: "auto" }),
  );
  if (age < MINUTE) return format.format(0, "second");
  if (age < HOUR) return format.format(-Math.floor(age / MINUTE), "minute");
  if (age < DAY) return format.format(-Math.floor(age / HOUR), "hour");
  return format.format(-Math.floor(age / DAY), "day");
}
