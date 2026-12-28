import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { useCatalogue } from "./useCatalogue";

test("an answer that says nothing new gives nothing to render, and a change only its own feed", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  // Rust sends new objects each time.
  const api = { ...base, catalogue: async () => structuredClone(await base.catalogue()) };
  const { result } = renderHook(() => useCatalogue(() => {}), { wrapper: ({ children }) => <ApiContext value={api}>{children}</ApiContext> });
  await waitFor(() => expect(result.current.catalogue).not.toBeNull());
  const before = result.current.catalogue!;
  await act(() => result.current.load());
  expect(result.current.catalogue).toBe(before);
  await base.followCatalogue(["tide_tables"]);
  await act(() => result.current.load());
  const changed = result.current.catalogue!.feeds.filter((feed, index) => feed !== before.feeds[index]);
  expect(changed.map(({ id }) => id)).toEqual(["tide_tables"]);
});
