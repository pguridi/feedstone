import { act, screen, waitFor } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { ImportReport } from "../api";
import { goFeeds, goHome, later, setUpBrowser, withoutFeeds } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { feedRow, showFeeds } from "./testing";

setUpBrowser();

const { move } = en.feeds;
const button = (name: string) => screen.getByRole("button", { name });
const report = () => screen.getByRole("group", { name: i18n.t("feeds.move.title") });

test("an import shows the new feeds, and how many there were", async () => {
  const { user } = await showFeeds();
  await user.click(button(move.import));
  expect(await feedRow("Imported One")).toBeVisible();
  expect(report()).toHaveTextContent("2 feeds were added. 1 was there already. 1 was left out, because");
});

test.each([
  ["en", { added: 1, present: 0, skipped: 0 }, "1 feed was added."],
  ["en", { added: 0, present: 2, skipped: 0 }, "No feed was added. 2 were there already."],
  ["es", { added: 1, present: 2, skipped: 3 }, "Se agregó 1 fuente. 2 ya estaban. 3 quedaron fuera"],
  ["pt", { added: 5, present: 1, skipped: 1 }, "5 fontes foram adicionadas. 1 já estava aqui. 1 ficou de fora"],
] as const)("in %s, an import of %j says %j", async (language, answer, text) => {
  await i18n.changeLanguage(language);
  const { user } = await showFeeds({ importFeeds: async () => answer });
  await user.click(button(i18n.t("feeds.move.import")));
  await waitFor(() => expect(report()).toHaveTextContent(text));
  if (answer.skipped === 0) expect(report()).not.toHaveTextContent("left out");
});

test.each([
  ["not_opml", en.feeds.adding_errors.not_opml],
  ["too_large", move.too_large],
  ["storage", move.import_failed],
])("an import that fails with %s says why", async (code, text) => {
  const { user } = await showFeeds({ importFeeds: () => Promise.reject(code) });
  await user.click(button(move.import));
  expect(await screen.findByRole("alert")).toHaveTextContent(text);
});

describe("an export", () => {
  test("leaves private feeds out unless they are included, and says how many", async () => {
    const exportFeeds = vi.fn(async (all: boolean) => ({ leftOut: all ? 0 : 2, tooLarge: false }));
    const { user } = await showFeeds({ exportFeeds });
    const include = await screen.findByRole("checkbox", { name: move.private });
    expect(include).not.toBeChecked();
    expect(include).toHaveAccessibleDescription(move.private_text);
    await user.click(button(move.export));
    await waitFor(() => expect(report()).toHaveTextContent(`${move.exported} 2 private feeds were left out.`));
    await user.click(include);
    await user.click(button(move.export));
    expect(exportFeeds.mock.calls).toEqual([[false], [true]]);
    await waitFor(() => expect(report()).not.toHaveTextContent("left out."));
    expect(report()).toHaveTextContent(move.exported);
  });

  test("of one private feed uses the singular", async () => {
    const { user } = await showFeeds();
    await screen.findByText("Query Plan");
    await user.click(button(move.export));
    await waitFor(() => expect(report()).toHaveTextContent("1 private feed was left out."));
  });

  test("that is too large to be imported again says so", async () => {
    const { user } = await showFeeds({ exportFeeds: async () => ({ leftOut: 1, tooLarge: true }) });
    await screen.findByText("Query Plan");
    await user.click(button(move.export));
    await waitFor(() =>
      expect(report()).toHaveTextContent(`${move.exported} ${move.exported_too_large} 1 private feed was left out.`));
  });

  test("that fails says so", async () => {
    const { user } = await showFeeds({ exportFeeds: () => Promise.reject("storage") });
    await screen.findByText("Query Plan");
    await user.click(button(move.export));
    expect(await screen.findByRole("alert")).toHaveTextContent(move.export_failed);
  });

  test("right after a refusal says that it is too soon to ask again", async () => {
    const { user } = await showFeeds({ exportFeeds: () => Promise.reject("too_soon") });
    await screen.findByText("Query Plan");
    await user.click(button(move.export));
    expect(await screen.findByRole("alert")).toHaveTextContent(en.feeds.adding_errors.too_soon);
  });

  test("is not offered without feeds", async () => {
    await showFeeds({ feeds: async () => [] });
    await screen.findByText(en.starter.title);
    expect(button(move.import)).toBeVisible();
    expect(screen.queryByRole("button", { name: move.export })).toBeNull();
    expect(screen.queryByRole("checkbox", { name: move.private })).toBeNull();
  });
});

test("cancelling shows nothing, and takes the last report away", async () => {
  let answer: ImportReport | null = { added: 1, present: 0, skipped: 0 };
  const { user } = await showFeeds({ importFeeds: async () => answer, exportFeeds: async () => null });
  await screen.findByText("Query Plan");
  await user.click(button(move.import));
  await waitFor(() => expect(report()).toHaveTextContent("1 feed was added."));
  answer = null;
  await user.click(button(move.import));
  await waitFor(() => expect(report()).not.toHaveTextContent("was added"));
  await user.click(button(move.export));
  expect(report()).not.toHaveTextContent(move.exported);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("the result of an import is gone when people come back to the screen", async () => {
  const { user } = await showFeeds({ importFeeds: async () => ({ added: 1, present: 0, skipped: 0 }) });
  await user.click(button(move.import));
  await waitFor(() => expect(report()).toHaveTextContent("1 feed was added."));
  await user.click(goHome());
  await user.click(goFeeds());
  expect(report()).not.toHaveTextContent("was added");
});

test("only one dialog opens at a time", async () => {
  const answer = later<ImportReport | null>();
  const importFeeds = vi.fn(() => answer.promise);
  const exportFeeds = vi.fn(async () => null);
  const { user } = await showFeeds({ importFeeds, exportFeeds });
  await screen.findByText("Query Plan");
  await user.click(button(move.import));
  await user.click(button(move.import));
  await user.click(button(move.export));
  expect(importFeeds).toHaveBeenCalledOnce();
  expect(exportFeeds).not.toHaveBeenCalled();
  await act(async () => answer.resolve(null));
  await user.click(button(move.export));
  expect(exportFeeds).toHaveBeenCalledOnce();
});

describe("an import that ends on another screen", () => {
  async function leave() {
    const answer = later<ImportReport | null>();
    const importFeeds = vi.fn(() => answer.promise);
    const { user } = await showFeeds({ importFeeds });
    await user.click(button(move.import));
    await user.click(goHome());
    return { answer, importFeeds, user };
  }

  test("says in a message what it added", async () => {
    const { answer } = await leave();
    await act(async () => answer.resolve({ added: 2, present: 0, skipped: 1 }));
    expect(await screen.findByText(/2 feeds were added. 1 was left out/)).toBeVisible();
  });

  test("says in a message why it failed", async () => {
    const { answer } = await leave();
    await act(async () => answer.reject("not_opml"));
    expect(await screen.findByText(en.feeds.adding_errors.not_opml)).toBeVisible();
  });

  test("cannot be started twice", async () => {
    const { user, importFeeds } = await leave();
    await user.click(goFeeds());
    await user.click(button(move.import));
    expect(importFeeds).toHaveBeenCalledOnce();
  });
});

test("without feeds there is only an import, and its words say so", async () => {
  await showFeeds({}, "one_list", await withoutFeeds());
  const part = await screen.findByRole("group", { name: "Import" });
  expect(part).not.toHaveTextContent(/export|take them/i);
});

test("numbers are written as in the language", async () => {
  await i18n.changeLanguage("pt");
  const { user } = await showFeeds({ importFeeds: async () => ({ added: 12345, present: 0, skipped: 0 }) });
  await user.click(button(i18n.t("feeds.move.import")));
  expect(await screen.findByText(/12\.345 fontes/)).toBeVisible();
});
