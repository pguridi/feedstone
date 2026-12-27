import en from "../locales/en.json";

type ErrorText = keyof typeof en.feeds.adding_errors;

/** The name of the message for a failure. One without a known code gets the general message. */
export const errorText = (code: unknown): ErrorText =>
  typeof code === "string" && Object.hasOwn(en.feeds.adding_errors, code) ? (code as ErrorText) : "unknown";
