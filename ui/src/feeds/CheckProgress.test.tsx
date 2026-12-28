import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { ApiContext } from "../api/context";
import { createSampleApi } from "../api/sample";
import i18n from "../i18n";
import en from "../locales/en.json";
import { CheckProgress } from "./CheckProgress";

afterEach(() => act(() => i18n.changeLanguage("en")));

function show() {
  const api = createSampleApi();
  const at = (unchecked: number) => <ApiContext value={api}><CheckProgress unchecked={unchecked} /></ApiContext>;
  const { container, rerender } = render(at(0));
  return { container, set: (unchecked: number) => rerender(at(unchecked)), at };
}

test("it counts from the highest number until all were checked, and then shows nothing", () => {
  const { container, set } = show();
  expect(container).toHaveTextContent("");
  set(800);
  expect(container).toHaveTextContent("0 of 800 checked");
  set(680);
  expect(container).toHaveTextContent("120 of 800 checked");
  set(1000);
  expect(container).toHaveTextContent("0 of 1,000 checked");
  set(0);
  expect(screen.queryByText(/checked$/)).toBeNull();
  set(5);
  expect(container).toHaveTextContent("0 of 5 checked");
});

test("a screen reader hears only the end", () => {
  const { set } = show();
  const news = screen.getByRole("status");
  expect(news).toBeEmptyDOMElement();
  set(8);
  set(3);
  expect(news).toBeEmptyDOMElement();
  expect(screen.getByText("5 of 8 checked").closest("[role=status], [aria-live]")).toBeNull();
  set(0);
  expect(news).toHaveTextContent(en.feeds.progress_done);
  expect(news).toHaveClass("sr-only");
});

test("it goes on counting on another screen", () => {
  const { set, at } = show();
  set(800);
  cleanup();
  render(at(600));
  expect(screen.getByText("200 of 800 checked")).toBeVisible();
});

test("numbers are written as in the language", async () => {
  await i18n.changeLanguage("pt");
  const { container, set } = show();
  set(12000);
  set(1);
  expect(container).toHaveTextContent("11.999 de 12.000 verificadas");
});
