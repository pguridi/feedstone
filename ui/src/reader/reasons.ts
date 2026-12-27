import type { ErrorCode } from "@/api";

const reasons: Partial<Record<ErrorCode, "offline" | "missing">> = {
  network: "offline", timeout: "offline", not_found: "missing",
};

/** The text for a failure, which can also be a code that this version does not know. */
export const reasonKey = (code: ErrorCode) => `reader.error.${reasons[code] ?? "other"}` as const;
