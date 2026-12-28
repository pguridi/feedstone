import type { ErrorCode, Missing, PageError } from "@/api";

const reasons: Partial<Record<ErrorCode, "offline" | "missing">> = {
  network: "offline", timeout: "offline", not_found: "missing",
};

/** The text for a failure, which can also be a code that this version does not know. */
export const reasonKey = (code: ErrorCode) => `reader.error.${reasons[code] ?? "other"}` as const;

/** A page can also be withheld: the site refuses us, or what it sends is no article. */
const pageReasons: Partial<Record<PageError, "offline" | "missing" | "withheld" | "too_large" | "home_page" | "other_page" | "not_a_page" | "subscribers_only">> = {
  ...reasons, refused: "withheld", not_a_feed: "withheld", too_large: "too_large",
  home_page: "home_page", other_page: "other_page", not_a_page: "not_a_page",
  subscribers_only: "subscribers_only",
};

/** Why the page is not shown, by what is missing without it. It stands above text that can be read, so it asks for nothing. */
export function pageReasonKey(code: PageError, missing: Missing | null) {
  // Both show a whole text, so the reason matters less than which text it is.
  if (missing === "update") return "reader.olderVersion";
  if (missing === "page") return "reader.feedText";
  if (missing === "pictures" && code === "unusable") return "reader.picturesError.unusable";
  return `reader.${missing === "pictures" ? "picturesError" : "pageError"}.${pageReasons[code] ?? "other"}` as const;
}
