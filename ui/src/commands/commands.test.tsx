import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { createSampleApi } from "../api/sample";
import { openMenu, ready, selectedRow, setUpBrowser, showMain } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import es from "../locales/es.json";
import pt from "../locales/pt.json";

setUpBrowser();

test.each([
  ["en", en],
  ["es", es],
  ["pt", pt],
] as const)("the menu finds every action by its name in %s", async (language, texts) => {
  await i18n.changeLanguage(language);
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard(openMenu);
  const field = await screen.findByRole("combobox");
  expect(field).toHaveFocus();
  const names = Object.values(texts.commands.names);
  expect(names.length).toBeGreaterThan(12);
  expect(screen.getAllByRole("option")).toHaveLength(names.length);
  for (const name of names) {
    fireEvent.change(field, { target: { value: name } });
    expect(screen.getAllByRole("option")[0]).toHaveTextContent(name);
  }
});

test("accents do not matter in a search", async () => {
  await i18n.changeLanguage("pt");
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard(openMenu);
  await user.keyboard("inicio");
  expect(screen.getAllByRole("option")[0]).toHaveTextContent("Início");
});

test("choosing an action runs it and closes the menu", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard(`j${openMenu}`);
  await user.keyboard("mark done{Enter}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(selectedRow()).toHaveTextContent(cards[2]!.title));
});

test("keys belong to the menu while it is open, and Escape only closes it", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard("{Enter}");
  await screen.findByRole("article");
  await user.keyboard(openMenu);
  await user.keyboard("je{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("article")).toBeInTheDocument();
  expect(await screen.findByRole("heading", { name: cards[0]!.title })).toBeVisible();
});

test("the menu says when nothing matches", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard(openMenu);
  await user.keyboard("zzzz");
  expect(screen.getByText("No matching actions")).toBeVisible();
});

test("an action that is not possible now is shown but not offered", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard(openMenu);
  const undo = await screen.findByRole("option", { name: /^Undo/ });
  expect(undo).toHaveAttribute("aria-disabled", "true");
  expect(within(undo).getByText("Z")).toBeInTheDocument();
});

test("the menu also opens from the sidebar", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.click(screen.getByRole("button", { name: /^Commands/ }));
  expect(await screen.findByRole("dialog")).toBeVisible();
});

test("a failed check for new articles gives a message", async () => {
  const base = createSampleApi();
  const { api, user } = showMain({ refresh: vi.fn(() => Promise.reject("network")) }, "one_list", base);
  await ready(api);
  await user.keyboard("r");
  expect(await screen.findByText(/could not check for new articles/i)).toBeVisible();
});

test("Escape gives the focus back to what had it", async () => {
  const { api, user } = showMain();
  await ready(api);
  await user.keyboard("j");
  const row = document.activeElement;
  await user.keyboard(openMenu);
  await user.keyboard("{Escape}");
  await waitFor(() => expect(row).toHaveFocus());
  await user.keyboard("/");
  await user.keyboard(`rust${openMenu}`);
  await screen.findByRole("dialog");
  await user.keyboard("{Escape}");
  const field = await screen.findByRole("searchbox");
  await waitFor(() => expect(field).toHaveFocus());
  await user.keyboard(" safe");
  expect(field).toHaveValue("rust safe");
});
