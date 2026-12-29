import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, expect, test, vi } from "vitest";
import type { Api } from "../api";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import { App } from "../App";
import { goFeeds, goHome, setUpBrowser, title, withoutFeeds } from "../home/testing";

setUpBrowser();
beforeAll(() => void Object.assign(Element.prototype, { hasPointerCapture: () => false, releasePointerCapture: () => {} }));

/** The whole app, as the browser shows it. */
function open(api: Api) {
  render(
    <ApiContext value={api}>
      <App />
    </ApiContext>,
  );
  return userEvent.setup();
}

const main = () => within(screen.getByRole("main"));
const press = (name: string | RegExp) => main().findByRole("button", { name });
const undo = () => screen.findByRole("button", { name: "Undo" });
const goDiscover = () => screen.getByRole("button", { name: "Discover" });
const followed = async (api: Api) => (await api.catalogue()).feeds.filter((feed) => feed.followed).map(({ id }) => id);
const names = () => [...document.querySelectorAll("[data-feeds] [data-name]")].map(({ textContent }) => textContent);

test("from the first start through Discover to a list of feeds", async () => {
  const api = await withoutFeeds();
  const look = vi.spyOn(api, "lookAtCatalogue");
  const user = open(api);
  await user.click(await screen.findByRole("checkbox", { name: "Science" }));
  await user.click(screen.getByRole("checkbox", { name: "Español" }));
  // A look around first, which keeps what was chosen.
  await user.click(await press("See all feeds"));
  await waitFor(() => expect(title()).toHaveTextContent("Discover"));
  await user.click(await press("Follow One Pan"));
  await press("Stop following One Pan");
  await user.click(await press("Stop following One Pan"));
  await user.click(await undo());
  await press("Stop following One Pan");
  expect(await followed(api)).toEqual(["one_pan"]);

  // In each language, with and without accents.
  const field = screen.getByRole("searchbox");
  await user.click(await press("Portuguese"));
  for (const [text, found] of [["science", "Lab Letters"], ["ciencia", "Bancada"], ["ciência", "Bancada"], ["laboratório", "Lab Letters"], ["laboratorio", "Cartas del Laboratorio"]] as const) {
    await user.clear(field);
    await user.type(field, text);
    await waitFor(() => expect(names(), text).toContain(found));
  }
  expect(look).not.toHaveBeenCalled();
  await user.clear(field);
  await user.type(field, "bancada");
  await user.click(await press("Latest articles"));
  expect(await main().findByText("Bancada: what changed this week")).toBeVisible();
  expect(look.mock.calls).toEqual([["bancada"]]);

  await user.click(goHome());
  await waitFor(() => expect(title()).toHaveTextContent("Home"));
  await user.click(goFeeds());
  expect(await main().findByRole("treeitem", { name: /One Pan/ })).toBeVisible();
});

test("from a stopped feed to another one and back, and Discover always knows", async () => {
  const api = createSampleApi();
  const user = open(api);
  await user.click(await screen.findByRole("button", { name: "Feeds" }));
  const stopped = () => within(screen.getByRole("region", { name: "Feeds that stopped working" }));
  const row = async (name: string) => within((await stopped().findByText(name)).closest("li")!);
  const before = (await api.feeds()).map(({ id }) => id);

  await user.click((await row("Paper Boats")).getByRole("button", { name: "Look for a new address" }));
  await user.click(await (await row("Paper Boats")).findByRole("button", { name: "Replace" }));
  await waitFor(() => expect(stopped().queryByText("Paper Boats")).toBeNull());
  await user.click(await undo());
  await row("Paper Boats");
  expect((await api.feeds()).map(({ id }) => id)).toEqual(before);

  await user.click((await row("Old Tree")).getByRole("button", { name: "Replace" }));
  await screen.findByText("The B-Tree took its place.");
  // The Undo of the message goes on over another screen.
  await user.click(goDiscover());
  await user.click(await press(/^All/));
  await press("Stop following The B-Tree");
  await user.click(await undo());
  await press("Follow The B-Tree");

  await user.click(goFeeds());
  await user.click((await row("El Molino")).getByRole("button", { name: "Follow it anyway" }));
  await waitFor(() => expect(stopped().queryByText("El Molino")).toBeNull());
  await user.click(await press(/^Import/));
  expect(await screen.findByText(/2 feeds were added/)).toBeVisible();
  await user.click(await press(/^Export/));
  expect((await api.feeds()).filter((feed) => feed.stopped).map(({ title }) => title)).toEqual(["Old Tree", "Paper Boats"]);
});
