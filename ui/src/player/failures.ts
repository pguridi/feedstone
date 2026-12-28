import type { ErrorCode } from "@/api";

/** The other codes say nothing about a file. */
const known = [
  "no_ranges", "not_media", "too_large", "too_soon", "not_found", "network", "timeout", "refused", "server",
  "blocked_address", "storage", "changed",
] as const satisfies ErrorCode[];

export const failureKey = (code: ErrorCode) =>
  `player.error.${known.find((one) => one === code) ?? "unknown"}` as const;
