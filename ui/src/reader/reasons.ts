import type { ErrorCode } from "@/api";

const reasons: Partial<Record<ErrorCode, "offline" | "missing">> = {
  network: "offline", timeout: "offline", not_found: "missing",
};

/** The text for a failure, which can also be a code that this version does not know. */
export const reasonKey = (code: ErrorCode) => `reader.error.${reasons[code] ?? "other"}` as const;

/** A page can also be withheld: the site refuses us, or what it sends is no article. */
const pageReasons: Partial<Record<ErrorCode, "offline" | "missing" | "withheld">> = {
  ...reasons, refused: "withheld", not_a_feed: "withheld",
};

/** Why only an excerpt is there. It stands above text that can be read, so it asks for nothing. */
export const pageReasonKey = (code: ErrorCode) => `reader.pageError.${pageReasons[code] ?? "other"}` as const;
