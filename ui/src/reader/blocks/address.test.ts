import { expect, test } from "vitest";
import { visibleAddress } from "./address";

test.each([
  ["https://docs.example/a?b#c", "docs.example"],
  ["https://docs.example:8443/", "docs.example:8443"],
  ["https://bank.example@evil.example/bank.example", "evil.example"],
  // The first letter is Cyrillic.
  ["https://аpple.example/", "xn--pple-43d.example"],
  ["mailto:ana@site.example?subject=Hi", "ana@site.example"],
  ["javascript:alert(1)", null],
  ["data:text/html,<script>", null],
  ["file:///etc/passwd", null],
  ["not an address", null],
])("%s shows %s", (url, expected) => {
  expect(visibleAddress(url)).toBe(expected);
});
