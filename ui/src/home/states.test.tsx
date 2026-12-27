import { act, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { Api } from "../api";
import { createSampleApi } from "../api/sample";
import i18n from "../i18n";
import { card, feed, home, manyArticles, pagedHome, press, ready, rows, selectedRow, setUpBrowser, showMain } from "./testing";

setUpBrowser();

/** Tells the app that its articles changed. */
const announce = (api: Api) => act(() => api.refresh());

test("Priority shows how many are left and can show more", async () => {
  const { api, user } = showMain();
  await ready(api);
  const priority = screen.getByRole("region", { name: "Priority" });
  expect(within(priority).getByText("10 left")).toBeVisible();
  await user.keyboard("e");
  expect(within(priority).getByText("9 left")).toBeVisible();
  await user.keyboard("j".repeat(8));
  await user.click(await screen.findByRole("button", { name: "Show more" }));
  expect(await within(priority).findByText(/^1\d left$/)).toBeVisible();
});

test("without important feeds, Priority explains how to mark one", async () => {
  const { user } = showMain({
    home: async () => home({ rest: [card("a")] }),
    feeds: async () => [feed({ important: false })],
  });
  expect(await screen.findByText(/Mark a feed as important/)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Choose feeds" }));
  expect(screen.getByRole("heading", { level: 1, name: "Feeds" })).toBeVisible();
});

test("with every pick done, Priority says so", async () => {
  showMain({ home: async () => home({ rest: [card("a")] }), feeds: async () => [feed()] });
  expect(await screen.findByText(/caught up/)).toBeVisible();
});

test.each([
  ["en", "No feeds yet", "Add a feed"],
  ["es", "Todavía no tienes fuentes", "Agregar una fuente"],
  ["pt", "Você ainda não tem fontes", "Adicionar uma fonte"],
])("without feeds, %s leads to adding one", async (language, title, button) => {
  await i18n.changeLanguage(language);
  const { user } = showMain({ home: async () => home(), feeds: async () => [] });
  expect(await screen.findByText(title)).toBeVisible();
  await user.click(screen.getByRole("button", { name: button }));
  expect(screen.queryByText(title)).toBeNull();
});

test("without a connection, the screen says so and can try again", async () => {
  const refresh = vi.fn(async () => {});
  const { user } = showMain({
    home: async () => home(),
    feeds: async () => [feed({ lastError: "network" }), feed({ id: "g", lastError: "network" })],
    refresh,
  });
  expect(await screen.findByText("No connection")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Check for new articles" }));
  expect(refresh).toHaveBeenCalledOnce();
});

test("when every feed fails for other reasons, the screen leads to them", async () => {
  const { user } = showMain({
    home: async () => home(),
    feeds: async () => [feed({ lastError: "server" }), feed({ id: "g", lastError: "network" })],
  });
  expect(await screen.findByText("Your feeds could not be loaded")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "See your feeds" }));
  expect(screen.getByRole("heading", { level: 1, name: "Feeds" })).toBeVisible();
});

test("with feeds that work but no articles, Home says so", async () => {
  showMain({ home: async () => home(), feeds: async () => [feed(), feed({ id: "g", lastError: "server" })] });
  expect(await screen.findByText("Nothing to read yet")).toBeVisible();
});

test.each([
  ["en", "Loading your articles"],
  ["es", "Cargando tus artículos"],
  ["pt", "Carregando seus artigos"],
])("loading is announced in %s", async (language, text) => {
  await i18n.changeLanguage(language);
  showMain({ home: () => new Promise(() => {}) });
  expect(screen.getByRole("status")).toHaveTextContent(text);
});

test.each([
  ["en", "Your articles could not be loaded", "Try again"],
  ["es", "No se pudieron cargar tus artículos", "Reintentar"],
  ["pt", "Não foi possível carregar seus artigos", "Tentar de novo"],
])("a failure is announced in %s, and can be tried again", async (language, text, retry) => {
  await i18n.changeLanguage(language);
  const base = createSampleApi();
  const load = vi.fn(base.home).mockRejectedValueOnce("storage");
  const { user } = showMain({ home: load }, "one_list", base);
  expect(await screen.findByRole("alert")).toHaveTextContent(text);
  await user.click(screen.getByRole("button", { name: retry }));
  expect((await screen.findAllByRole("listitem")).length).toBeGreaterThan(5);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a change that is not stored is taken back, with a message", async () => {
  const { api, user } = showMain({
    setDone: () => Promise.reject("storage"),
    setSaved: () => Promise.reject("storage"),
  });
  const cards = await ready(api);
  await user.keyboard("e");
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
  await user.keyboard("s");
  await waitFor(() => expect(within(selectedRow()!).queryByText("Saved")).toBeNull());
});

test("more articles that fail to load can be tried again", async () => {
  const pages = pagedHome(30, 20);
  let fail = true;
  const { user } = showMain({
    home: (cursor) => (cursor && fail ? Promise.reject("storage") : pages(cursor)),
  });
  await screen.findAllByRole("listitem");
  press("j", 19);
  expect(await screen.findByText("More articles could not be loaded")).toBeVisible();
  fail = false;
  await user.click(screen.getByRole("button", { name: "Try again" }));
  await user.keyboard("jj");
  await waitFor(() => expect(selectedRow()).toHaveTextContent("Title 21"));
});

test("new articles appear without moving the selection", async () => {
  let rest = [card("a"), card("b"), card("c")];
  const { api, user } = showMain({ home: async () => home({ rest }) });
  await screen.findAllByRole("listitem");
  await user.keyboard("j");
  rest = [card("new"), ...rest];
  await announce(api);
  expect(screen.getByText("Title new")).toBeVisible();
  expect(selectedRow()).toHaveTextContent("Title b");
});

test("pages already loaded stay after new articles arrive", async () => {
  const { api } = showMain({ home: pagedHome(90, 40) });
  await screen.findAllByRole("listitem");
  press("j", 30);
  await act(async () => {});
  press("j", 20);
  expect(selectedRow()).toHaveTextContent("Title 50");
  await announce(api);
  press("j", 1);
  expect(selectedRow()).toHaveTextContent("Title 51");
});

test("a list that was requested before an item was done does not bring it back", async () => {
  const base = createSampleApi(manyArticles(12));
  let release = () => {};
  let slow = false;
  const { api, user } = showMain({
    home: async (cursor) => {
      const found = await base.home(cursor);
      if (slow) await new Promise<void>((resolve) => (release = resolve));
      return found;
    },
  }, "one_list", base);
  await screen.findAllByRole("listitem");
  slow = true;
  await announce(api);
  await user.keyboard("e");
  slow = false;
  await act(async () => release());
  await waitFor(() => expect(selectedRow()).toHaveTextContent("Article number 1"));
  expect(screen.queryByText("Article number 0")).toBeNull();
});

test("undo works after the list was loaded again", async () => {
  const { api, user } = showMain({});
  const cards = await ready(api);
  await user.keyboard("e");
  await announce(api);
  await user.keyboard("z");
  await waitFor(() => expect(selectedRow()).toHaveTextContent(cards[0]!.title));
});

test("Saved lists saved articles, and done ones stay there", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard("sjs");
  await user.click(screen.getByRole("button", { name: "Saved" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Saved" })).toBeVisible();
  await waitFor(() => expect(rows()).toHaveLength(2));
  const [first, second] = (await api.saved(null)).items;
  expect(selectedRow()).toHaveTextContent(first!.title);
  await user.keyboard("e");
  expect(selectedRow()).toHaveTextContent(second!.title);
  expect(rows()).toHaveLength(2);
  // Undo still works from the other list.
  await user.click(screen.getByRole("button", { name: /^Home/ }));
  await waitFor(() => expect(selectedRow()).toHaveTextContent(cards.find(({ id }) => id !== first!.id)!.title));
  await user.keyboard("z");
  await waitFor(async () => expect((await api.home(null)).priority).toHaveLength(10));
  await waitFor(() => expect(selectedRow()).toHaveTextContent(first!.title));
});

test("the Undo button of a message still works from another list", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard("se");
  await user.click(screen.getByRole("button", { name: "Saved" }));
  await waitFor(() => expect(rows()).toHaveLength(1));
  await user.click(await screen.findByRole("button", { name: "Undo" }));
  await waitFor(async () => expect((await api.home(null)).priority).toHaveLength(10));
  await waitFor(() => expect(rows()).toHaveLength(1));
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
});

test("an article marked done twice needs one undo", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard("s");
  await user.click(screen.getByRole("button", { name: "Saved" }));
  await waitFor(() => expect(rows()).toHaveLength(1));
  await user.keyboard("eez");
  await user.click(screen.getByRole("button", { name: /^Commands/ }));
  expect(await screen.findByRole("option", { name: /^Undo/ })).toHaveAttribute("aria-disabled", "true");
});

test("Saved explains itself when empty", async () => {
  const { user } = showMain();
  await user.click(screen.getByRole("button", { name: "Saved" }));
  expect(await screen.findByText("Nothing saved yet")).toBeVisible();
});

test("hostile titles are ordinary text in their own direction", async () => {
  const titles = ["<img src=x onerror=alert(1)>", "x".repeat(300), "مرحبا بالعالم"];
  showMain({ home: async () => home({ rest: titles.map((title, i) => card(`${i}`, { title })) }) });
  for (const title of titles) {
    expect(await screen.findByText(title)).toHaveAttribute("dir", "auto");
  }
  expect(document.querySelector("img")).toBeNull();
});
