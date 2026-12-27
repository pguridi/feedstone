import type { ErrorCode } from "@/api";

const reasons: Partial<Record<ErrorCode, "offline" | "missing">> = {
  network: "offline", timeout: "offline", not_found: "missing",
};

/** The text for a failure, which can also be a code that this version does not know. */
export const reasonKey = (code: ErrorCode) => `reader.error.${reasons[code] ?? "other"}` as const;

const pageReasons: Partial<Record<ErrorCode, "offline" | "missing" | "withheld">> = {
  network: "offline", timeout: "offline", not_found: "missing", refused: "withheld", not_a_feed: "withheld",
};

/** Why only an excerpt is there. It stands above text that can be read, so it asks for nothing. */
export const pageReasonKey = (code: ErrorCode) => `reader.pageError.${pageReasons[code] ?? "other"}` as const;
