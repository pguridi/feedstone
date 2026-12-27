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

export const isErrorCode = (value: unknown): value is ErrorCode =>
  typeof value === "string" && Object.hasOwn(codes, value);
