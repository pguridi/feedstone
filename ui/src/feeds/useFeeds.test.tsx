import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import type { FeedInfo } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { useFeeds } from "./useFeeds";

test("an answer that says nothing new gives nothing to render, also for stopped feeds", async () => {
  const base = createSampleApi();
  let change: (feed: FeedInfo) => void = () => {};
  // Rust sends new objects each time.
  const feeds = async () => {
    const all = structuredClone(await base.feeds());
    all.forEach(change);
    return all;
  };
  const { result } = renderHook(() => useFeeds(() => {}), {
    wrapper: ({ children }) => <ApiContext value={{ ...base, feeds }}>{children}</ApiContext>,
  });
  await waitFor(() => expect(result.current.feeds).not.toBeNull());
  const before = result.current.feeds!;
  expect(before.filter(({ stopped }) => stopped?.replacement)).not.toEqual([]);
  await act(() => result.current.load());
  expect(result.current.feeds).toBe(before);
  const changed = async (next: typeof change) => {
    const old = result.current.feeds!;
    change = next;
    await act(() => result.current.load());
    return result.current.feeds!.filter((feed, index) => feed !== old[index]).map(({ id }) => id);
  };
  expect(await changed(({ id, stopped }) => id === "paper_boats" && (stopped!.canLook = false))).toEqual(["paper_boats"]);
  expect(await changed(({ id, stopped }) => {
    if (id === "paper_boats") stopped!.canLook = false;
    if (id === "old_tree") stopped!.replacement!.link = "https://other.example/feed";
  })).toEqual(["old_tree"]);
});
