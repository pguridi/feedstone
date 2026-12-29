import { expect, test } from "vitest";
import { imageAddress, mediaAddress, visibleAddress } from "./address";

test.each([
  ["https://docs.example/a?b#c", "docs.example"],
  ["https://docs.example:8443/", "docs.example:8443"],
  ["https://bank.example@evil.example/bank.example", "evil.example"],
  // The first letter is Cyrillic.
  ["https://аpple.example/", "xn--pple-43d.example"],
  ["mailto:ana@site.example?subject=Hi", "ana@site.example"],
  ["mailto:ana@site.example?cc=evil@evil.example", "ana@site.example, evil@evil.example"],
  ["mailto:?to=a@x.example&BCC=b@x.example,c%40x.example", "a@x.example, b@x.example, c@x.example"],
  ["mailto:a@x.example,b@x.example?cc=c@x.example&bcc=d@x.example,e@x.example", "a@x.example, b@x.example, c@x.example +2"],
  ["mailto:ana+news@site.example", "ana+news@site.example"],
  ["mailto:%C3%A1na@site.example%0ax", "%C3%A1na@site.example%0Ax"],
  ["mailto:%E2%80%AEana@site.example", "%E2%80%AEana@site.example"],
  ["mailto:%zz", "%zz"],
  ["mailto:?subject=Hi", "mailto:"],
  ["javascript:alert(1)", null],
  ["data:text/html,<script>", null],
  ["file:///etc/passwd", null],
  ["ftp://files.example/a", null],
  ["blob:https://site.example/1", null],
  ["feedstone-image://localhost/a/0", null],
  ["tauri://localhost/", null],
  ["wss://site.example/", null],
  ["not an address", null],
])("%s shows %s", (url, expected) => {
  expect(visibleAddress(url)).toBe(expected);
});

test("an ID cannot change the address of a file", () => {
  expect(mediaAddress(7, { articleId: "../a?b#c", item: 2, hash: "0000000a" })).toBe("feedstone-media://localhost/7/..%2Fa%3Fb%23c/2/0000000a");
});

test("a picture of an old version has the version in its address", () => {
  // The same as in `images.rs`.
  const url = "https://images.example/b.png";
  expect(imageAddress("a1", 1, url)).toBe("feedstone-image://localhost/a1/1/3c954e1c");
  expect(imageAddress("a1", 1, url, "../v")).toBe("feedstone-image://localhost/a1/..%2Fv/1/3c954e1c");
});
