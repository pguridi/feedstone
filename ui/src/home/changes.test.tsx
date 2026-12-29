import { act, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import type { Home } from "../api";
import { createSampleApi } from "../api/sample";
import {
  announce, card, goHome, goSaved, home, later, manyArticles, manyCards, pagedHome, press, ready, rows, selectedRow, setUpBrowser,
  showMain,
} from "./testing";

// Loading and storing, when answers are slow, fail or come in another order.

setUpBrowser();

test("a check for new articles that ends in another list leaves that list alone", async () => {
  const answer = later<void>();
  const base = createSampleApi();
  await base.setSaved((await base.home(null)).rest[0]!.id, true);
  const { user } = showMain({ refresh: () => answer.promise }, "one_list", base);
  await screen.findAllByRole("listitem");
  await user.keyboard("r");
  await user.click(goSaved());
  await waitFor(() => expect(rows()).toHaveLength(1));
  await act(async () => answer.resolve());
  expect(rows()).toHaveLength(1);
  expect(screen.queryByRole("status")).toBeNull();
});

test("an undo that is stored after changing the list shows in the list of now", async () => {
  const base = createSampleApi();
  const answer = later<void>();
  const { api, user } = showMain({
    setDone: async (id, done) => {
      if (!done) await answer.promise;
      await base.setDone(id, done);
    },
  }, "one_list", base);
  const cards = await ready(api);
  await user.keyboard("s");
  await user.click(goSaved());
  await waitFor(() => expect(rows()).toHaveLength(1));
  await user.keyboard("ez");
  await user.click(goHome());
  await act(async () => answer.resolve());
  await waitFor(() => expect(within(screen.getByRole("main")).getByText(cards[0]!.title)).toBeVisible());
});

test("a list that was asked for earlier does not replace a newer one", async () => {
  const old = later<void>();
  let calls = 0;
  const { api } = showMain({
    home: async () => {
      calls += 1;
      const id = `${calls}`;
      if (calls === 2) await old.promise;
      return home({ rest: [card(id)] });
    },
  });
  await screen.findByText("Title 1");
  await announce(api);
  await announce(api);
  expect(await screen.findByText("Title 3")).toBeVisible();
  await act(async () => old.resolve());
  expect(screen.getByText("Title 3")).toBeVisible();
  expect(screen.queryByText("Title 2")).toBeNull();
});

test("an article that comes in two pages is shown once", async () => {
  showMain({
    home: async (cursor) =>
      cursor ? home({ rest: [card("b"), card("c")] }) : home({ rest: [card("a"), card("b")], next: "b" }),
  });
  expect(await screen.findByText("Title c")).toBeVisible();
  expect(screen.getAllByText("Title b")).toHaveLength(1);
});

test("a failed Show more says so", async () => {
  const { api, user } = showMain({ morePriority: () => Promise.reject("storage") });
  await ready(api);
  await user.click(await screen.findByRole("button", { name: "Show more" }));
  expect(await screen.findByText("More articles could not be loaded")).toBeVisible();
  expect(rows().length).toBeGreaterThan(5);
});

test("pages keep loading after a failed reload", async () => {
  const pages = pagedHome(60, 20);
  const slow = later<void>();
  let isDown = false;
  let first = true;
  const { api } = showMain({
    home: async (cursor) => {
      if (cursor === null && isDown) throw "storage";
      if (cursor !== null && first) {
        first = false;
        await slow.promise;
      }
      return pages(cursor);
    },
  });
  await screen.findAllByRole("listitem");
  isDown = true;
  await announce(api);
  await act(async () => slow.resolve());
  press("j", 25);
  await waitFor(() => {
    press("j", 1);
    expect(selectedRow()).toHaveTextContent(/Title [2-5]\d/);
  });
});

test("done, undone and done again still offers undo", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard("e");
  expect(await screen.findByText("Marked as done")).toBeVisible();
  await user.keyboard("ze");
  // The first message has left.
  await waitFor(() => expect(screen.getAllByRole("button", { name: "Undo" })).toHaveLength(1));
  const undo = screen.getByRole("button", { name: "Undo" });
  expect(undo.closest("[data-sonner-toast]")).toHaveAttribute("data-removed", "false");
  await user.click(undo);
  await waitFor(() => expect(selectedRow()).toHaveTextContent(cards[0]!.title));
});

test("the message names the article that is done, as ordinary text", async () => {
  const title = "<img src=x onerror=alert(1)>".repeat(20);
  const { user } = showMain({ home: async () => home({ rest: [card("a", { title }), card("b")] }) });
  await screen.findAllByRole("listitem");
  await user.keyboard("e");
  const message = (await screen.findByText("Marked as done")).closest<HTMLElement>("[data-sonner-toast]")!;
  const name = within(message).getByText(title);
  expect(name).toHaveAttribute("dir", "auto");
  expect(name).toHaveClass("truncate");
  expect(document.querySelector("img:not([data-icon], [data-thumbnail])")).toBeNull();
});

test("changes to one article are sent one after another", async () => {
  const first = later<void>();
  const sent: boolean[] = [];
  const { api, user } = showMain({
    setSaved: (_, saved) => {
      sent.push(saved);
      return sent.length === 1 ? first.promise : Promise.resolve();
    },
  });
  await ready(api);
  await user.keyboard("ss");
  expect(sent).toEqual([true]);
  await act(async () => first.resolve());
  expect(sent).toEqual([true, false]);
});

test("when saving fails twice in a row, the article shows what is stored", async () => {
  const answers = [later<void>(), later<void>()];
  let sent = 0;
  const { api, user } = showMain({ setSaved: () => answers[sent++]!.promise });
  await ready(api);
  await user.keyboard("ss");
  await act(async () => answers[0]!.reject("storage"));
  await act(async () => answers[1]!.reject("storage"));
  expect(within(selectedRow()!).queryByText("Saved")).toBeNull();
});

test("when a change fails after one that was stored, the stored one shows", async () => {
  let sent = 0;
  const { api, user } = showMain({
    setSaved: () => (++sent === 1 ? Promise.resolve() : Promise.reject("storage")),
  });
  await ready(api);
  await user.keyboard("s");
  await user.keyboard("s");
  await waitFor(() => expect(sent).toBe(2));
  expect(within(selectedRow()!).getByText("Saved")).toBeInTheDocument();
});

test("when done and undo both fail, the article is there and there is nothing to undo", async () => {
  const answers = [later<void>(), later<void>()];
  let sent = 0;
  const { api, user } = showMain({ setDone: () => answers[sent++]!.promise });
  const cards = await ready(api);
  await user.keyboard("ez");
  await act(async () => answers[0]!.reject("storage"));
  await act(async () => answers[1]!.reject("storage"));
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
  await user.keyboard("z");
  expect(sent).toBe(2);
});

test("a failed undo says so, and can be tried again", async () => {
  const base = createSampleApi(manyArticles(5));
  let isDown = true;
  const { user } = showMain({
    setDone: (id, done) => (!done && isDown ? Promise.reject("storage") : base.setDone(id, done)),
  }, "one_list", base);
  await screen.findAllByRole("listitem");
  await user.keyboard("e");
  await user.keyboard("z");
  expect(await screen.findByText("This could not be saved. Try again.")).toBeVisible();
  expect(selectedRow()).toHaveTextContent("Article number 1");
  isDown = false;
  await user.keyboard("z");
  await waitFor(() => expect(selectedRow()).toHaveTextContent("Article number 0"));
});

test("an undo that can never succeed says so, and makes way for the one before", async () => {
  const base = createSampleApi(manyArticles(5));
  const { user } = showMain({
    setDone: (id, done) => (!done && id === "many-1" ? Promise.reject("not_found") : base.setDone(id, done)),
  }, "one_list", base);
  await screen.findAllByRole("listitem");
  await user.keyboard("e");
  await user.keyboard("e");
  await user.keyboard("z");
  expect(await screen.findByText("This can no longer be undone.")).toBeVisible();
  await user.keyboard("z");
  await waitFor(() => expect(selectedRow()).toHaveTextContent("Article number 0"));
});

test("an original page that does not open says so", async () => {
  const { api, user } = showMain({ openOriginal: () => Promise.reject("not_found") });
  await ready(api);
  await user.keyboard("o");
  expect(await screen.findByText("The original page could not be opened.")).toBeVisible();
});

test("a page that was asked for during a reload does not bring the old list back", async () => {
  const [reload, page] = [later<Home>(), later<Home>()];
  const old = home({ rest: manyCards(80), next: "next" });
  let isReloading = false;
  const { api } = showMain({
    home: (cursor) => (cursor ? page.promise : isReloading ? reload.promise : Promise.resolve(old)),
  });
  await screen.findAllByRole("listitem");
  isReloading = true;
  await announce(api);
  press("j", 79);
  await act(async () => reload.resolve(home({ rest: [card("new"), ...manyCards(80)] })));
  await act(async () => page.resolve(home({ rest: manyCards(5, "more ") })));
  press("k", 80);
  expect(await screen.findByText("Title new", {}, { timeout: 1000 })).toBeInTheDocument();
});

test("a reload keeps the page that arrived while it ran", async () => {
  const reload = later<Home>();
  let isReloading = false;
  const first = home({ rest: manyCards(80), next: "next" });
  const again = later<Home>();
  const pages = [Promise.resolve(home({ rest: manyCards(5, "more ") })), again.promise];
  const { api } = showMain({
    home: async (cursor) => (cursor ? pages.shift()! : isReloading ? reload.promise : first),
  });
  await screen.findAllByRole("listitem");
  isReloading = true;
  await announce(api);
  press("j", 79);
  await act(async () => {});
  press("j", 3);
  expect(selectedRow()).toHaveTextContent("Title more 2");
  await act(async () => reload.resolve(first));
  expect(selectedRow()).toHaveTextContent("Title more 2");
  await act(async () => again.resolve(home({ rest: manyCards(5, "more ") })));
  expect(selectedRow()).toHaveTextContent("Title more 2");
});
