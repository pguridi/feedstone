import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { useCatalogue } from "./useCatalogue";

async function open(api: Api) {
  const { result } = renderHook(() => useCatalogue(() => {}), { wrapper: ({ children }) => <ApiContext value={api}>{children}</ApiContext> });
  await waitFor(() => expect(result.current.catalogue).not.toBeNull());
  return result;
}

test("an answer that says nothing new gives nothing to render, and a change only its own feed", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  // Rust sends new objects each time.
  const api = { ...base, catalogue: async () => structuredClone(await base.catalogue()) };
  const result = await open(api);
  const before = result.current.catalogue!;
  await act(() => result.current.load());
  expect(result.current.catalogue).toBe(before);
  await base.followCatalogue(["tide_tables"]);
  await act(() => result.current.load());
  const changed = result.current.catalogue!.feeds.filter((feed, index) => feed !== before.feeds[index]);
  expect(changed.map(({ id }) => id)).toEqual(["tide_tables"]);
});

test("a feed that is there twice, in two spellings of its address, is unfollowed and restored as one", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  const there = new Set(["old", "new"]);
  const api = {
    ...base,
    // Rust names one of them.
    catalogue: async () => {
      const all = await base.catalogue();
      return { ...all, feeds: all.feeds.map((feed) => (feed.id === "tide_tables" ? { ...feed, followed: [...there].at(-1) ?? null } : feed)) };
    },
    removeFeed: async (id: string) => void there.delete(id),
    restoreFeed: async (id: string) => void there.add(id),
  };
  const result = await open(api);
  const followed = () => result.current.catalogue!.feeds.find(({ id }) => id === "tide_tables")!.followed;
  expect(followed()).toBe("new");
  let removed: string[] = [];
  await act(async () => void (removed = await result.current.unfollow("tide_tables")));
  expect(there.size).toBe(0);
  await waitFor(() => expect(followed()).toBeNull());
  await act(() => result.current.restore("tide_tables", removed));
  expect([...there].sort()).toEqual(["new", "old"]);
  await waitFor(() => expect(followed()).not.toBeNull());
});

test("a feed that cannot be removed is not asked for again and again", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  await base.followCatalogue(["tide_tables"]);
  const removeFeed = vi.fn(async () => {});
  const api = { ...base, removeFeed };
  const result = await open(api);
  await act(async () => void (await result.current.unfollow("tide_tables")));
  expect(removeFeed).toHaveBeenCalledTimes(1);
});

test("the icon that ships goes away when the address of a followed feed has a new owner", async () => {
  const base = createSampleApi(undefined, { isSilent: true });
  let hasNewOwner = false;
  const catalogue = async () => {
    const all = await base.catalogue();
    return { ...all, feeds: all.feeds.map((feed) => (feed.id === "query_plan" && hasNewOwner ? { ...feed, icon: null } : feed)) };
  };
  const result = await open({ ...base, catalogue });
  const icon = () => result.current.catalogue!.feeds.find(({ id }) => id === "query_plan")!.icon;
  expect(icon()).not.toBeNull();
  hasNewOwner = true;
  await act(() => result.current.load());
  expect(icon()).toBeNull();
});
