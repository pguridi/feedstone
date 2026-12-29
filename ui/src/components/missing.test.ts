import { expect, test } from "vitest";
import { isMissing, retryMissing, setMissing } from "./missing";

test("only the last files that were missing are remembered, until they are tried again", () => {
  for (let i = 0; i < 1500; i++) setMissing(`${i}`);
  expect(isMissing("499")).toBe(false);
  expect(isMissing("500")).toBe(true);
  expect(isMissing("1499")).toBe(true);
  retryMissing();
  expect(isMissing("1499")).toBe(false);
});
