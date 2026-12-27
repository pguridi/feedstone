import { act, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { Toaster } from "@/components/ui/sonner";
import { expect, test, vi } from "vitest";
import type { Api, Settings } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { later, setUpBrowser } from "../home/testing";
import en from "../locales/en.json";
import { useStoredSettings } from "./useStoredSettings";

// The one queue for every setting, used by the settings screen and by the reader.

setUpBrowser();

async function start(changes: Partial<Api> = {}, base = createSampleApi()) {
  const wrapper = ({ children }: { children: ReactNode }) => (
    <ApiContext value={{ ...base, ...changes }}>
      {children}
      <Toaster />
    </ApiContext>
  );
  const { result } = renderHook(() => useStoredSettings(), { wrapper });
  await waitFor(() => expect(result.current.reading).toBeDefined());
  return { base, now: () => result.current, change: (...args: Parameters<typeof result.current.change>) => act(async () => result.current.change(...args)) };
}

/** Saves that the test ends one by one. */
function slowSaves(base: Api) {
  const saves: { settings: Settings; end: () => Promise<void>; fail: () => Promise<void> }[] = [];
  const saveSettings = (settings: Settings) => {
    const answer = later<Settings>();
    saves.push({
      settings,
      end: () => act(async () => answer.resolve(await base.saveSettings(settings))),
      fail: () => act(async () => answer.reject("storage")),
    });
    return answer.promise;
  };
  return { saves, saveSettings };
}

test("one save runs at a time, and the changes made meanwhile are stored together after it", async () => {
  const base = createSampleApi();
  const { saves, saveSettings } = slowSaves(base);
  const { change } = await start({ saveSettings }, base);
  await change({ theme: "dark" });
  await change({ layout: "three_panes" });
  await change({ theme: "light" });
  await change({ reader: { size: 25 } });
  expect(saves).toHaveLength(1);
  await saves[0]!.end();
  expect(saves).toHaveLength(2);
  await saves[1]!.end();
  expect(await base.settings()).toMatchObject({ theme: "light", layout: "three_panes", reader: { size: 25, font: "serif" } });
  expect(saves).toHaveLength(2);
});

test("a choice does not jump back between two saves", async () => {
  const base = createSampleApi();
  const { saves, saveSettings } = slowSaves(base);
  const { change, now } = await start({ saveSettings }, base);
  await change({ theme: "dark" });
  await change({ theme: "light" });
  await change({ reader: { size: 25 } });
  await saves[0]!.end();
  expect(now().settings).toMatchObject({ theme: "light", reader: { size: 25 } });
  await saves[1]!.end();
  expect(now().settings).toMatchObject({ theme: "light", reader: { size: 25 } });
});

test("when the first of two saves fails, both changes are stored with the second, without a message", async () => {
  const base = createSampleApi();
  const { saves, saveSettings } = slowSaves(base);
  const { change, now } = await start({ saveSettings }, base);
  await change({ theme: "dark" });
  await change({ layout: "three_panes" });
  await saves[0]!.fail();
  await saves[1]!.end();
  expect(await base.settings()).toMatchObject({ theme: "dark", layout: "three_panes" });
  expect(now().settings).toMatchObject({ theme: "dark", layout: "three_panes" });
  expect(screen.queryByText(en.home.not_stored)).toBeNull();
});

test("when both kinds fail, the choice goes back and the page keeps the reading change", async () => {
  const base = createSampleApi();
  const saveSettings = vi.fn(base.saveSettings).mockRejectedValue("storage");
  const { change, now } = await start({ saveSettings }, base);
  await change({ reader: { size: 25 } });
  expect(now().readingFailed).toBe(true);
  expect(screen.queryByText(en.home.not_stored)).toBeNull();
  await change({ theme: "dark" });
  expect(await screen.findByText(en.home.not_stored)).toBeVisible();
  expect(now().settings).toMatchObject({ theme: "auto", reader: { size: 25 } });
  saveSettings.mockImplementation(base.saveSettings);
  await change({ layout: "three_panes" });
  expect(await base.settings()).toMatchObject({ theme: "auto", layout: "three_panes", reader: { size: 25 } });
  expect(now().readingFailed).toBe(false);
});

test("without the stored settings the defaults are used for reading, and a change shows", async () => {
  const { change, now } = await start({ settings: () => Promise.reject("storage") });
  expect(now().settings).toBeUndefined();
  await change({ reader: { size: 25 } });
  expect(now().reading).toMatchObject({ size: 25, font: "serif" });
});
