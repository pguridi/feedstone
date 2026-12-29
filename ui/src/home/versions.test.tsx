import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { versionedArticles } from "../api/sample-versions";
import { later, opened, openMenu, openReader, setUpBrowser, showMain } from "./testing";

setUpBrowser();

/** Opens an article of the sample that has versions. */
async function openArticle(name: RegExp, changes: Parameters<typeof showMain>[0] = {}, layout = "one_list") {
  const base = createSampleApi(versionedArticles);
  const setSaved = vi.fn(base.setSaved);
  const setDone = vi.fn(base.setDone);
  const openOriginal = vi.fn(base.openOriginal);
  const { user } = showMain({ setSaved, setDone, openOriginal, ...changes }, layout, base);
  await user.click(await screen.findByText(name));
  await openReader();
  const press = async (button: RegExp) => user.click(await screen.findByRole("button", { name: button }));
  const openOld = async () => {
    await press(/^\d versions$/);
    await user.click((await screen.findAllByRole("menuitemradio", { checked: false })).at(-1)!);
    await screen.findByText(/^This is the version/);
  };
  const compare = async () => {
    await press(/^See what changed$/);
    await screen.findByText(/^What changed from/);
  };
  return { user, press, openOld, compare, calls: () => [setSaved, setDone, openOriginal].map(({ mock }) => mock.calls.length) };
}

const offered = async (names: RegExp[]) => {
  const all = [];
  for (const name of names) all.push((await screen.findByRole("option", { name })).getAttribute("aria-disabled") !== "true");
  return all;
};
const onArticle = [/^Save or remove/, /^Mark as done/, /^Open original/];

test.each(["one_list", "three_panes"])("nothing happens to an article while another text is on the screen: %s", async (layout) => {
  const { user, press, openOld, compare, calls } = await openArticle(/^Harbour light stays open/, {}, layout);
  for (const [open, leave] of [[openOld, /^Back to the newest$/], [compare, /^Close comparison$/]] as const) {
    await open();
    await user.keyboard("seo");
    expect(calls()).toEqual([0, 0, 0]);
    expect(opened()).not.toBeNull();
    for (const name of ["Save", "Done", "Open original"]) expect(screen.queryByRole("button", { name })).toBeNull();
    await user.keyboard(openMenu);
    expect(await offered(onArticle)).toEqual([false, false, false]);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await press(leave);
  }
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
  await user.keyboard("os");
  expect(calls()).toEqual([1, 0, 1]);
});

test("a saved text keeps its place while the one that waits is read", async () => {
  const { user, openOld, calls } = await openArticle(/^Una receta de pan/);
  await openOld();
  await user.keyboard("s");
  await user.keyboard("{Escape}");
  expect(calls()).toEqual([0, 0, 0]);
  expect(within(await openReader()).getByRole("button", { name: "Saved" })).toBeVisible();
  expect(screen.getByText(/^There is a newer version/)).toBeVisible();
});

test("the keys work again in the next article", async () => {
  const { user, openOld, calls } = await openArticle(/^Harbour light stays open/);
  await openOld();
  await user.keyboard("k");
  await waitFor(() => expect(screen.queryByText(/^This is the version/)).toBeNull());
  await user.keyboard("s");
  expect(calls()).toEqual([1, 0, 0]);
});

test("a version that comes while the article is left changes nothing for the next one", async () => {
  const version = later<never>();
  const { user, press, calls } = await openArticle(/^Harbour light stays open/, { openVersion: () => version.promise });
  await press(/^\d versions$/);
  await user.click((await screen.findAllByRole("menuitemradio")).at(-1)!);
  await user.keyboard("{Escape}");
  await act(async () => version.resolve({} as never));
  expect(opened()).toBeNull();
  await user.keyboard("s");
  expect(calls()).toEqual([1, 0, 0]);
});

test("N goes to the next change and Shift with N back, also from the menu, and both stop at the ends", async () => {
  const { user, compare, press } = await openArticle(/^Harbour light stays open/);
  const change = (n: number) => screen.getByRole("group", { name: `Change ${n} of 5` });
  await user.keyboard("n");
  await user.keyboard(openMenu);
  expect(await offered([/^Next change/, /^Previous change/])).toEqual([false, false]);
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await compare();
  await user.keyboard("n");
  expect(change(2)).toHaveFocus();
  await user.keyboard("nn");
  expect(change(4)).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: "N", shiftKey: true });
  expect(change(3)).toHaveFocus();
  await user.keyboard(`${openMenu}next change{Enter}`);
  await waitFor(() => expect(change(4)).toHaveFocus());
  await user.keyboard("nnn");
  expect(change(5)).toHaveFocus();
  await user.keyboard(openMenu);
  expect(await offered([/^Next change/, /^Previous change/])).toEqual([false, true]);
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("button", { name: "Previous change" })).toHaveAttribute("title", "Previous change (Shift+N)");
  await press(/^Close comparison$/);
  await user.keyboard("n");
  expect(opened()).not.toBeNull();
});
