import type { AiProblem, ErrorCode, SyncError, UpdateError } from "./types";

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

/** The usual codes that a command of the AI can give. */
type UsualOfAi = Extract<
  ErrorCode,
  | "invalid_link" | "blocked_address" | "not_found" | "network" | "timeout" | "too_large" | "refused" | "server"
  | "storage" | "too_new" | "not_allowed" | "too_soon" | "unknown"
>;
export type AiErrorCode = AiProblem | UsualOfAi;

const aiErrors: Record<AiErrorCode, true> = {
  invalid_link: true,
  blocked_address: true,
  not_found: true,
  network: true,
  timeout: true,
  too_large: true,
  refused: true,
  server: true,
  storage: true,
  too_new: true,
  not_allowed: true,
  too_soon: true,
  unknown: true,
  needs_https: true,
  bad_key: true,
  no_list: true,
  moved: true,
  no_access: true,
  no_secret_store: true,
  no_key: true,
  not_connected: true,
  key_refused: true,
  account_not_allowed: true,
  no_choice: true,
  auto: true,
  job_paused: true,
  model_gone: true,
  needs_limit: true,
  no_cost: true,
  limit: true,
  busy: true,
  no_money: true,
  down: true,
  too_dear: true,
  model_failed: true,
};

export const aiErrorCodes = Object.keys(aiErrors) as AiErrorCode[];

/** The same for the commands of the AI. Each has a text below `ai.errors`. */
export const toAiError = (error: unknown): AiErrorCode =>
  typeof error === "string" && Object.hasOwn(aiErrors, error) ? (error as AiErrorCode) : "unknown";
