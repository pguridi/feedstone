import { act, renderHook } from "@testing-library/react";
import { expect, test } from "vitest";
import { retryMissing, setMissing, useMissing } from "./missing";

test("only the last files that were missing are remembered, until they are tried again", () => {
  const { result } = renderHook(useMissing);
  for (let i = 0; i < 1500; i++) setMissing(`${i}`);
  expect(result.current.has("499")).toBe(false);
  expect(result.current.has("500")).toBe(true);
  expect(result.current.has("1499")).toBe(true);
  act(retryMissing);
  expect(result.current.size).toBe(0);
});
