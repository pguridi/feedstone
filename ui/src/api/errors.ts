import type { ErrorCode } from "./types";

const codes: Record<ErrorCode, true> = {
  not_a_feed: true,
  invalid_link: true,
  blocked_address: true,
  not_found: true,
  network: true,
  timeout: true,
  too_large: true,
  refused: true,
  server: true,
  storage: true,
  unknown: true,
};

export const errorCodes = Object.keys(codes) as ErrorCode[];

export const isErrorCode = (value: unknown): value is ErrorCode =>
  typeof value === "string" && Object.hasOwn(codes, value);

/** The code of a failure, whatever was thrown. */
export const toErrorCode = (error: unknown): ErrorCode => (isErrorCode(error) ? error : "unknown");
