import type { ErrorCode, SyncError, UpdateError } from "./types";

const codes: Record<ErrorCode, true> = {
  not_a_feed: true,
  invalid_link: true,
  blocked_address: true,
  not_found: true,
  gone: true,
  other_feed: true,
  network: true,
  timeout: true,
  too_large: true,
  refused: true,
  server: true,
  storage: true,
  too_new: true,
  not_opml: true,
  not_allowed: true,
  too_soon: true,
  no_ranges: true,
  not_media: true,
  changed: true,
  unknown: true,
};

export const errorCodes = Object.keys(codes) as ErrorCode[];

export const isErrorCode = (value: unknown): value is ErrorCode =>
  typeof value === "string" && Object.hasOwn(codes, value);

/** The code of a failure, whatever was thrown. */
export const toErrorCode = (error: unknown): ErrorCode => (isErrorCode(error) ? error : "unknown");

const updateErrors: Record<UpdateError, true> = {
  offline: true,
  unavailable: true,
  refused: true,
  not_installed: true,
};

/** The same for the commands about updates, which have codes of their own. */
export const toUpdateError = (error: unknown): UpdateError =>
  typeof error === "string" && Object.hasOwn(updateErrors, error) ? (error as UpdateError) : "unavailable";

const syncProblems: Record<Exclude<SyncError, ErrorCode>, true> = {
  needs_https: true,
  wrong_login: true,
  unknown_server: true,
  moved: true,
  no_access: true,
  no_secret_store: true,
  not_connected: true,
  waits: true,
};

/** The same for the commands of the sync, which have these besides the usual ones. */
export const toSyncError = (error: unknown): SyncError =>
  typeof error === "string" && Object.hasOwn(syncProblems, error) ? (error as SyncError) : toErrorCode(error);
