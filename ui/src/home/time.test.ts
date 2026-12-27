import { expect, test } from "vitest";
import { timeAgo } from "./time";

const now = Date.UTC(2026, 11, 27, 12);
const ago = (minutes: number) => new Date(now - minutes * 60_000).toISOString();

test("recent dates are relative, in the chosen language", () => {
  expect(timeAgo(ago(20), now, "en")).toBe("20m ago");
  expect(timeAgo(ago(119), now, "en")).toBe("1h ago");
  expect(timeAgo(ago(24 * 60), now, "en")).toBe("yesterday");
  expect(timeAgo(ago(3 * 60), now, "es")).toBe("hace 3 h");
  expect(timeAgo(ago(3 * 60), now, "pt")).toBe("há 3 h");
});

test("this minute and the future are now", () => {
  expect(timeAgo(ago(0.5), now, "en")).toBe("now");
  expect(timeAgo(ago(-500), now, "en")).toBe("now");
});

test("after a week it is a date, with the year only when it is another one", () => {
  expect(timeAgo("2026-12-01T12:00:00Z", now, "en")).toBe("Dec 1");
  expect(timeAgo("2024-12-01T12:00:00Z", now, "en")).toBe("Dec 1, 2024");
});

test("a date that cannot be read is left out", () => {
  expect(timeAgo("soon", now, "en")).toBe("");
});
