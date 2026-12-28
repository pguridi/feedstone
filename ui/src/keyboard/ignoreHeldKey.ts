import type { KeyboardEvent } from "react";

/** For a button that must not be pressed again and again while Enter is held. */
export const ignoreHeldKey = (event: KeyboardEvent) => {
  if (event.repeat) event.preventDefault();
};
