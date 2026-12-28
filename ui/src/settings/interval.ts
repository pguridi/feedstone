import type { Interval } from "../api";

export type FixedInterval = Exclude<Interval, "automatic">;

export const minutesOf: Record<FixedInterval, number> = { m15: 15, m30: 30, h1: 60, h3: 180, h12: 720, h24: 1440 };

export const fixedIntervals = Object.keys(minutesOf) as FixedInterval[];

/** Every choice, in the order in which they are offered. */
export const intervals: Interval[] = ["automatic", ...fixedIntervals];
