// @vitest-environment node
import { expect, test } from "vitest";
import { isAllowed } from "../scripts/check-licenses.mjs";

test.each(["MIT", "MPL-2.0", "(MIT OR GPL-3.0)", "Apache-2.0 AND MIT", "MIT OR Apache-2.0"])(
  "%s is allowed",
  (license) => expect(isAllowed(license)).toBe(true),
);

test.each([
  "GPL-3.0",
  "AGPL-3.0-or-later",
  "LGPL-2.1",
  "MIT AND GPL-3.0",
  "(MIT OR ISC) AND GPL-3.0",
  "Apache-2.0 WITH Something-exception",
  "Unknown",
  "SEE LICENSE IN LICENSE",
  "",
])("%s is refused", (license) => expect(isAllowed(license)).toBe(false));
