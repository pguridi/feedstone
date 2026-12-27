import type { ErrorCode } from "../api";
import { isErrorCode } from "../api/errors";

/** The name of the message for a failure. One without a known code gets the general message. */
export const errorText = (code: unknown): ErrorCode => (isErrorCode(code) ? code : "unknown");
