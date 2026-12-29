import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { type LayoutProps, layouts } from "../layouts";
import { manyArticles, openReader, pass, press, ready, rows, selectedRow, setUpBrowser, showMain } from "./testing";

setUpBrowser();
afterEach(() => {
  delete layouts.test;
});

describe.each(["one_list", "three_panes"])("in %s", (layout) => {
  test("J and K move the selection, and stop at the ends", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    expect(selectedRow()).toHaveTextContent(cards[0]!.title);
    await user.keyboard("k");
    expect(selectedRow()).toHaveTextContent(cards[0]!.title);
    await user.keyboard("jj");
    expect(selectedRow()).toHaveTextContent(cards[2]!.title);
    expect(selectedRow()).toHaveFocus();
    await user.keyboard("k");
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  });

  test("the selection goes from Priority into everything else", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("j".repeat(10));
    expect(selectedRow()).toHaveTextContent(cards[10]!.title);
  });

  test("Enter opens, and Escape returns to the same place", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("jj{Enter}");
    const article = await screen.findByRole("article");
    expect(await within(article).findByRole("heading", { name: cards[2]!.title })).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    expect(selectedRow()).toHaveTextContent(cards[2]!.title);
    expect(selectedRow()).toHaveFocus();
    expect(within(selectedRow()!).getByText("Read")).toBeInTheDocument();
  });

  test("a click opens an article", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.click(screen.getByRole("button", { name: new RegExp(`^${cards[1]!.title}`) }));
    const article = await screen.findByRole("article");
    expect(await within(article).findByRole("heading", { name: cards[1]!.title })).toBeVisible();
  });

  test("while reading, J shows the next article without opening the ones passed over", async () => {
    vi.useFakeTimers();
    const base = createSampleApi();
    const openArticle = vi.fn(base.openArticle);
    showMain({ openArticle }, layout, base);
    await pass(0);
    const { priority } = await base.home(null);
    fireEvent.click(selectedRow()!);
    await pass(0);
    expect(screen.getByRole("heading", { level: 1, name: priority[0]!.title })).toBeVisible();
    for (let i = 0; i < 3; i++) {
      press("j", 1);
      await pass(100);
    }
    expect(openArticle).toHaveBeenCalledExactlyOnceWith(priority[0]!.id, true);
    await pass(1_000);
    expect(screen.getByRole("heading", { level: 1, name: priority[3]!.title })).toBeVisible();
    expect(new Set(openArticle.mock.calls.map(([id]) => id))).toEqual(new Set([priority[0]!.id, priority[3]!.id]));
  });

  test("E marks done, selects the next item and offers undo", async () => {
    const base = createSampleApi();
    const setDone = vi.fn(base.setDone);
    const { api, user } = showMain({ setDone }, layout, base);
    const cards = await ready(api);
    await user.keyboard("je");
    expect(setDone).toHaveBeenCalledExactlyOnceWith(cards[1]!.id, true);
    expect(selectedRow()).toHaveTextContent(cards[2]!.title);
    expect(screen.queryByRole("button", { name: new RegExp(`^${cards[1]!.title}`) })).toBeNull();
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    expect(setDone).toHaveBeenLastCalledWith(cards[1]!.id, false);
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  });

  test("E while reading goes back to the list, on the next item", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("{Enter}");
    await screen.findByRole("article");
    await user.keyboard("e");
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
    expect(selectedRow()).toHaveFocus();
  });

  test("Z brings back everything marked done, last one first", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("eez");
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
    await user.keyboard("z");
    expect(selectedRow()).toHaveTextContent(cards[0]!.title);
    await waitFor(async () => expect((await api.home(null)).priority).toHaveLength(10));
  });

  test("S saves, and again removes it", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("s");
    expect(within(selectedRow()!).getByText("Saved")).toBeInTheDocument();
    expect((await api.saved(null)).items.map(({ id }) => id)).toEqual([cards[0]!.id]);
    await user.keyboard("s");
    expect(within(selectedRow()!).queryByText("Saved")).toBeNull();
    expect((await api.saved(null)).items).toEqual([]);
  });

  test("the buttons above the article do the same as the keys", async () => {
    const base = createSampleApi();
    const openOriginal = vi.fn(base.openOriginal);
    const { api, user } = showMain({ openOriginal }, layout, base);
    const cards = await ready(api);
    await user.keyboard("{Enter}");
    const article = await openReader();
    await user.click(within(article).getByRole("button", { name: "Save" }));
    expect((await api.saved(null)).items.map(({ id }) => id)).toEqual([cards[0]!.id]);
    await user.click(within(article).getByRole("button", { name: "Open original" }));
    expect(openOriginal).toHaveBeenCalledExactlyOnceWith(cards[0]!.id);
    await user.click(within(article).getByRole("button", { name: "Done" }));
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  });

  test("the last item can be done, and the selection moves up", async () => {
    const { user } = showMain({}, layout, createSampleApi(manyArticles(2)));
    await screen.findAllByRole("listitem");
    await user.keyboard("je");
    expect(selectedRow()).toHaveTextContent("Article number 0");
    await user.keyboard("e");
    expect(selectedRow()).toBeNull();
    await user.keyboard("jke{Enter}s");
  });

  test("keys do nothing while typing in a field, or with a modifier", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    const field = document.body.appendChild(document.createElement("input"));
    await user.click(field);
    await user.keyboard("jes");
    expect(field).toHaveValue("jes");
    field.remove();
    await user.keyboard("{Control>}j{/Control}{Alt>}e{/Alt}{Meta>}s{/Meta}");
    expect(selectedRow()).toHaveTextContent(cards[0]!.title);
    expect((await api.saved(null)).items).toEqual([]);
  });

  test("a held E marks only one as done", async () => {
    const { api, user } = showMain({}, layout);
    const cards = await ready(api);
    await user.keyboard("{e>5/}");
    expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  });

  test("2,000 articles draw only a few rows, and the selection stays among them", async () => {
    showMain({}, layout, createSampleApi(manyArticles(2000)));
    await screen.findAllByRole("listitem");
    expect(rows().length).toBeLessThan(60);
    // Past the first page of the API.
    press("j", 90);
    await act(async () => {});
    press("j", 40);
    await waitFor(() => expect(selectedRow()).toHaveTextContent("Article number 130"));
    expect(selectedRow()).toHaveFocus();
    expect(rows().length).toBeLessThan(60);
  }, 20_000);
});

test("only one list has a Back button, because three panes keep the list in view", async () => {
  const { user } = showMain();
  await screen.findAllByRole("listitem");
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("button", { name: "Back" }));
  expect(screen.queryByRole("article")).not.toBeInTheDocument();
});

test("three panes have no Back button", async () => {
  const { user } = showMain({}, "three_panes");
  await screen.findAllByRole("listitem");
  await user.keyboard("{Enter}");
  await screen.findByRole("article");
  expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
});

test("a layout whose ID the settings know only has to be registered", async () => {
  layouts.test = ({ list, selection, commands, Reader }: LayoutProps) => (
    <div>
      <p>{`${list.sections.length} sections, ${selection.selectedId}`}</p>
      <button onClick={commands.open.run}>go</button>
      {selection.openId && <Reader articleId={selection.openId} />}
    </div>
  );
  const { api, user } = showMain({}, "test");
  const { priority } = await api.home(null);
  expect(await screen.findByText(`2 sections, ${priority[0]!.id}`)).toBeVisible();
  await user.keyboard("j");
  expect(screen.getByText(`2 sections, ${priority[1]!.id}`)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "go" }));
  expect(await screen.findByRole("heading", { name: priority[1]!.title })).toBeVisible();
});

test("an unknown layout falls back to one list", async () => {
  const { api } = showMain({}, "constructor");
  await ready(api);
  expect(selectedRow()).toBeInTheDocument();
});
