import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { type LayoutProps, layouts } from "../layouts";
import { ArticleList } from "./ArticleList";
import {
  announce, card, goHome, goSaved, home, later, manyArticles, manyCards, opened, openReader, pagedHome, pass, press, ready, resize, rows, scrollTo, scroller, selectedRow,
  setUpBrowser, showMain,
} from "./testing";

// There is one current article: the highlight, the open one, the focus and every key mean the same.

setUpBrowser();
afterEach(() => {
  delete layouts.test;
});

const settings = "{Control>},{/Control}";

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test("Home still shows the current article after another screen", async () => {
    const { user } = showMain({}, layout, createSampleApi(manyArticles(300)));
    await screen.findAllByRole("listitem");
    press("j", 35);
    await user.keyboard(settings);
    await user.click(goHome());
    expect(selectedRow()).toHaveTextContent("Article number 35");
    expect(selectedRow()).toHaveFocus();
  });

  test("each list keeps its own place, also past the first page", async () => {
    const { user } = showMain({
      home: pagedHome(60, 20),
      saved: async () => ({ items: [card("x"), card("y")], next: null }),
    }, layout);
    await screen.findAllByRole("listitem");
    press("j", 15);
    await act(async () => {});
    press("j", 15);
    expect(selectedRow()).toHaveTextContent("Title 30");
    await user.click(goSaved());
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Title x"));
    await user.keyboard("j");
    await user.click(goHome());
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Title 30"));
    await user.click(goSaved());
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Title y"));
  });

  test("undo while reading brings the article back and stays with the open one", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("e{Enter}");
    expect(await screen.findByRole("heading", { name: cards[1]!.title })).toBeVisible();
    await user.keyboard("z");
    await waitFor(async () => expect((await api.home(null)).priority[0]!.id).toBe(cards[0]!.id));
    expect(await screen.findByText(cards[0]!.title)).toBeInTheDocument();
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
    await user.keyboard("j");
    expect(await screen.findByRole("heading", { name: cards[2]!.title })).toBeVisible();
    expect(selectedRow()).toHaveTextContent(cards[2]!.title);
  });

  test("a failure that arrives while reading another article stays with the open one", async () => {
    const answer = later<void>();
    const { api, user } = showMain({ setDone: () => answer.promise }, layout);
    const cards = await ready(api);
    await user.keyboard("e{Enter}");
    await screen.findByRole("heading", { name: cards[1]!.title });
    await act(async () => answer.reject("storage"));
    expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
    expect(screen.getByRole("heading", { name: cards[1]!.title })).toBeInTheDocument();
  });

  test("when the open article leaves the list, J opens the one that took its place", async () => {
    let rest = ["a", "b", "c", "d"].map((id) => card(id));
    const { api, user } = showMain({
      home: async () => home({ rest }),
      openArticle: async (id) => ({ ...(await sample.openArticle("en-1", true)), id, title: `Title ${id}` }),
    }, layout);
    await screen.findAllByRole("listitem");
    await user.keyboard("j{Enter}");
    expect(await screen.findByRole("heading", { name: "Title b" })).toBeVisible();
    rest = rest.filter(({ id }) => id !== "b");
    await announce(api);
    expect(screen.getByRole("heading", { name: "Title b" })).toBeInTheDocument();
    expect(selectedRow()).toBeNull();
    await user.keyboard("j");
    expect(await screen.findByRole("heading", { name: "Title c" })).toBeVisible();
    await user.keyboard("k");
    expect(await screen.findByRole("heading", { name: "Title a" })).toBeVisible();
  });

  test("J and K take the focus, so that Enter opens what is highlighted", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    act(() => goHome().focus());
    await user.keyboard("jj{Enter}");
    expect(await screen.findByRole("heading", { name: cards[2]!.title })).toBeVisible();
  });

  test("the focus starts on the current article, and stays when that one disappears", async () => {
    let rest = ["a", "b", "c"].map((id) => card(id));
    const { api, user } = showMain({ home: async () => home({ rest }) }, layout);
    await screen.findAllByRole("listitem");
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("j");
    rest = [card("a"), card("c")];
    await announce(api);
    expect(selectedRow()).toHaveTextContent("Title c");
    expect(selectedRow()).toHaveFocus();
  });

  test("scrolling away with the mouse takes the current article along", async () => {
    const base = createSampleApi(manyArticles(80));
    const setDone = vi.fn(base.setDone);
    const { user } = showMain({ setDone }, layout, base);
    await screen.findAllByRole("listitem");
    await scrollTo(1500);
    const current = selectedRow()!;
    expect(current).toHaveFocus();
    expect(placeOf(current)).toBeGreaterThanOrEqual(44);
    expect(placeOf(current)).toBeLessThan(150);
    const title = current.textContent!.match(/Article number \d+/)![0];
    await user.keyboard("e");
    expect(setDone).toHaveBeenCalledExactlyOnceWith(`many-${title.split(" ").at(-1)}`, true);
    await scrollTo(0);
    expect(placeOf(selectedRow()!)).toBeLessThan(800);
  });

  test("after a small scroll, Enter opens the highlighted article", async () => {
    const base = createSampleApi(manyArticles(80));
    const openArticle = vi.fn(base.openArticle);
    const { user } = showMain({ openArticle }, layout, base);
    await screen.findAllByRole("listitem");
    await user.keyboard("j");
    const old = selectedRow()!;
    await scrollTo(120);
    expect(old).toBeInTheDocument();
    expect(selectedRow()).not.toBe(old);
    expect(selectedRow()).toHaveFocus();
    const title = selectedRow()!.textContent!.match(/Article number \d+/)![0];
    await user.keyboard("{Enter}");
    expect(openArticle).toHaveBeenCalledExactlyOnceWith(`many-${title.split(" ").at(-1)}`, true);
  });

  test("the wheel moves the highlight at once, also while the list still scrolls for J", async () => {
    showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    press("j", 1);
    // The library reports the end of its scroll late.
    vi.spyOn(globalThis, "queueMicrotask").mockImplementation(() => {});
    fireEvent.wheel(selectedRow()!, { deltaY: 120 });
    await scrollTo(120);
    expect(placeOf(selectedRow()!)).toBeGreaterThanOrEqual(44);
    expect(selectedRow()).toHaveFocus();
  });

  test("a scroll that the list does not hear of, right after J, still moves the highlight", async () => {
    showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    press("j", 1);
    scroller().scrollTop = 120;
    await waitFor(() => expect(placeOf(selectedRow()!)).toBeGreaterThanOrEqual(44));
    expect(scroller().scrollTop).toBe(120);
    expect(selectedRow()).toHaveFocus();
  });

  test("a heading that is higher with larger text covers no article", async () => {
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.querySelector(":scope > h2") ? 88 : 50;
    });
    showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    expect(placeOf(selectedRow()!)).toBe(88);
    await scrollTo(1500);
    expect(placeOf(selectedRow()!)).toBeGreaterThanOrEqual(88);
    // Going up, a row stops below the heading that sticks.
    press("j", 5);
    press("k", 15);
    expect(scroller().scrollTop).toBeGreaterThan(0);
    expect(placeOf(selectedRow()!)).toBeGreaterThanOrEqual(88);
  });

  test("scrolling does not take the focus from another place", async () => {
    const { user } = showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    await user.keyboard("j");
    act(() => goHome().focus());
    await scrollTo(120);
    expect(selectedRow()).not.toHaveTextContent("Article number 1");
    expect(goHome()).toHaveFocus();
  });

  test("scrolling does not take the focus from a button in the list", async () => {
    const { user } = showMain({}, layout);
    const button = await screen.findByRole("button", { name: "Show more" });
    await user.keyboard("j");
    act(() => button.focus());
    await scrollTo(120);
    expect(selectedRow()).toBeInTheDocument();
    expect(button).toHaveFocus();
  });

  test.each([
    ["the window gets smaller", { window: 400 }],
    ["the rows get taller", { row: 90 }],
  ])("the current article is in view again after %s", async (_, size: { window?: number; row?: number }) => {
    const { user } = showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    press("j", 11);
    await resize(size);
    await waitFor(() =>
      expect(placeOf(selectedRow()!) + (size.row ?? 50)).toBeLessThanOrEqual(size.window ?? 800),
    );
    expect(placeOf(selectedRow()!)).toBeGreaterThanOrEqual(44);
    expect(selectedRow()).toHaveTextContent("Article number 11");
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("j");
    expect(selectedRow()).toHaveTextContent("Article number 12");
  });

  test("scrolling the list does not change the open article", async () => {
    if (layout === "one_list") return;
    const { user } = showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    await user.keyboard("{Enter}");
    await screen.findByRole("heading", { name: "Article number 0" });
    await scrollTo(1500);
    await user.keyboard("j");
    expect(await screen.findByRole("heading", { name: "Article number 1" })).toBeVisible();
    expect(selectedRow()).toHaveTextContent("Article number 1");
  });

  test("Space scrolls the list and does not open", async () => {
    const { user } = showMain({}, layout, createSampleApi(manyArticles(80)));
    await screen.findAllByRole("listitem");
    await user.keyboard(" ");
    expect(opened()).toBeNull();
    expect(scroller().scrollTop).toBeGreaterThan(500);
    await user.keyboard("{Shift>} {/Shift}");
    expect(scroller().scrollTop).toBe(0);
  });

  test("Enter that is still held from before does not open", async () => {
    const { api } = showMain({}, layout);
    await ready(api);
    // Not prevented means that the browser clicks the button.
    expect(fireEvent.keyDown(selectedRow()!, { key: "Enter", repeat: true })).toBe(false);
    expect(fireEvent.keyDown(selectedRow()!, { key: "Enter" })).toBe(true);
  });

  test("Escape right after J does not open the next article", async () => {
    vi.useFakeTimers();
    const base = createSampleApi();
    const openArticle = vi.fn(base.openArticle);
    showMain({ openArticle }, layout, base);
    await pass(0);
    const { priority } = await base.home(null);
    fireEvent.click(selectedRow()!);
    await pass(0);
    expect(opened()).toBeInTheDocument();
    press("j", 1);
    await pass(100);
    press("Escape", 1);
    await pass(1_000);
    expect(opened()).toBeNull();
    expect(openArticle).toHaveBeenCalledExactlyOnceWith(priority[0]!.id, true);
    expect(selectedRow()).toHaveTextContent(priority[1]!.title);
  });

  test("Escape closes the reading settings first, and then the article", async () => {
    const { api, user } = showMain({}, layout);
    await ready(api);
    await user.keyboard("{Enter}");
    await openReader();
    await user.click(screen.getByRole("button", { name: "Reading settings" }));
    await user.click(await screen.findByRole("slider", { name: "Text size" }));
    // Keys belong to the panel.
    await user.keyboard("je");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("slider")).toBeNull());
    expect(opened()).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(opened()).toBeNull();
  });

  test("the focus goes to the reader, which scrolls by itself", async () => {
    const { api, user } = showMain({}, layout);
    await ready(api);
    await user.keyboard("{Enter}");
    const article = await openReader();
    expect(article).toHaveFocus();
    expect(article.parentElement).not.toHaveClass("overflow-auto");
    expect(article.parentElement).toHaveClass("h-full");
    act(() => goHome().focus());
    await user.keyboard("j");
    expect(article).toHaveFocus();
  });

  test("changing the screen closes the article", async () => {
    const { api, user } = showMain({}, layout);
    await ready(api);
    await user.keyboard("{Enter}");
    await screen.findByRole("article");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(goHome());
    expect(selectedRow()).toBeInTheDocument();
    expect(opened()).toBeNull();
  });
});

const sample = createSampleApi();

/** Where a row is in the window of the list. */
const placeOf = (row: HTMLElement) =>
  parseFloat(row.closest("section")!.style.top) + parseFloat(row.closest("li")!.style.top) - scroller().scrollTop;

test("articles that arrive above do not move what is on the screen", async () => {
  let rest = manyCards(80);
  const { api } = showMain({ home: async () => home({ rest }) });
  await screen.findAllByRole("listitem");
  await scrollTo(1500);
  press("j", 5);
  const current = selectedRow()!.textContent;
  const before = placeOf(selectedRow()!);
  rest = [...manyCards(30, "new "), ...rest];
  await announce(api);
  expect(scroller().scrollTop).toBeGreaterThan(2500);
  expect(selectedRow()!.textContent).toBe(current);
  expect(placeOf(selectedRow()!)).toBeCloseTo(before, 0);
});

test("the current article is in view after the list has changed completely", async () => {
  let rest = manyCards(80);
  const { api } = showMain({ home: async () => home({ rest }) });
  await screen.findAllByRole("listitem");
  press("j", 30);
  rest = manyCards(12, "new ");
  await announce(api);
  expect(selectedRow()).toHaveTextContent("Title new 11");
  expect(placeOf(selectedRow()!)).toBeLessThan(800);
  rest = manyCards(60, "other ");
  await announce(api);
  expect(selectedRow()).toHaveFocus();
  expect(placeOf(selectedRow()!)).toBeLessThan(800);
});

test("at the top, new articles show, and the current one stays in view", async () => {
  let rest = manyCards(20);
  const { api, user } = showMain({ home: async () => home({ rest }) });
  await screen.findAllByRole("listitem");
  await user.keyboard("j");
  rest = [card("new"), ...rest];
  await announce(api);
  expect(scroller().scrollTop).toBe(0);
  rest = [...manyCards(30, "more "), ...rest];
  await announce(api);
  expect(selectedRow()).toHaveTextContent("Title 1");
  expect(placeOf(selectedRow()!)).toBeLessThan(800);
});

test("a short list starts at the top when its rows are taller than expected", async () => {
  await resize({ row: 90 });
  showMain({ home: async () => home({ rest: manyCards(13) }) });
  await screen.findAllByRole("listitem");
  await act(async () => {});
  expect(scroller().scrollTop).toBe(0);
});

test("two lists in one layout share the current article", async () => {
  layouts.test = ({ list, selection, commands, Reader }: LayoutProps) => (
    <>
      {list.sections.map((section) => (
        <ArticleList
          key={section.id}
          list={{ ...list, sections: [section] }}
          selection={selection}
          commands={commands}
        />
      ))}
      {selection.openId && <Reader articleId={selection.openId} />}
    </>
  );
  const base = createSampleApi(manyArticles(300));
  const load = vi.fn(base.home);
  const { api, user } = showMain({ home: load }, "test", base);
  const cards = await ready(api);
  await act(async () => {});
  // The list of picks has no next page to ask for.
  expect(load.mock.calls.filter(([cursor]) => cursor !== null)).toEqual([]);
  await user.keyboard("j".repeat(12));
  expect(document.querySelectorAll("li [aria-current=true]")).toHaveLength(1);
  expect(selectedRow()).toHaveTextContent(cards[12]!.title);
  expect(selectedRow()).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("heading", { name: cards[12]!.title })).toBeVisible();
});

test("a saved article says so on its button", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard("{Enter}");
  const article = await openReader();
  await user.click(within(article).getByRole("button", { name: "Save" }));
  const saved = within(article).getByRole("button", { name: "Saved" });
  expect(saved).toHaveAttribute("title", "Remove from saved (S)");
  await user.click(saved);
  expect(within(article).getByRole("button", { name: "Save" })).toBeVisible();
});

test("an open article that left the list still shows and stores changes", async () => {
  const base = createSampleApi();
  const { api, user } = showMain({}, "one_list", base);
  const all = await ready(api);
  await base.setSaved(all[0]!.id, true);
  await user.click(goSaved());
  await user.keyboard("{Enter}");
  const article = await openReader();
  await user.keyboard("s");
  await announce(api);
  expect(within(article).getByRole("button", { name: "Save" })).toBeVisible();
  await user.keyboard("s");
  expect(within(article).getByRole("button", { name: "Saved" })).toBeVisible();
  expect((await api.saved(null)).items).toHaveLength(1);
});

test("a heading stays on one line, over its rows", async () => {
  const { api } = showMain();
  await ready(api);
  expect(rows().length).toBeGreaterThan(0);
  expect(screen.getByRole("heading", { name: "Everything else" })).toHaveClass("shrink-0", "whitespace-nowrap");
  expect(screen.getByText("newest first")).toHaveClass("truncate");
});
