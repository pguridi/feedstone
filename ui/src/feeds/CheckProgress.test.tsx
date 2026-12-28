import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { goHome, goFeeds, announce, pass, setUpBrowser, showMain } from "../home/testing";
import i18n from "../i18n";
import en from "../locales/en.json";
import { CheckProgress } from "./CheckProgress";
import { useCheckTotal } from "./useCheckTotal";

setUpBrowser();
afterEach(() => act(() => i18n.changeLanguage("en")));

function show() {
  function Progress({ unchecked }: { unchecked: number | undefined }) {
    const total = useCheckTotal(unchecked);
    return unchecked !== undefined && <CheckProgress unchecked={unchecked} total={total} />;
  }
  const { container, rerender } = render(<Progress unchecked={undefined} />);
  return { container, set: (unchecked: number) => rerender(<Progress unchecked={unchecked} />) };
}

test("it counts from the highest number until all were checked, and then shows nothing", () => {
  const { container, set } = show();
  expect(container).toBeEmptyDOMElement();
  set(0);
  expect(container).toHaveTextContent("");
  set(800);
  expect(container).toHaveTextContent("0 of 800 feeds checked");
  set(680);
  expect(container).toHaveTextContent("120 of 800 feeds checked");
  set(1000);
  expect(container).toHaveTextContent("0 of 1,000 feeds checked");
  set(0);
  expect(screen.queryByText(/checked$/)).toBeNull();
  set(5);
  expect(container).toHaveTextContent("0 of 5 feeds checked");
});

test("a screen reader hears only the end", () => {
  const { set } = show();
  set(0);
  const news = screen.getByRole("status");
  expect(news).toBeEmptyDOMElement();
  set(8);
  set(3);
  expect(news).toBeEmptyDOMElement();
  expect(screen.getByText("5 of 8 feeds checked").closest("[role=status], [aria-live]")).toBeNull();
  set(0);
  expect(news).toHaveTextContent(en.feeds.progress_done);
  expect(news).toHaveClass("sr-only");
});

test("numbers are written as in the language", async () => {
  await i18n.changeLanguage("pt");
  const { container, set } = show();
  set(12000);
  set(1);
  expect(container).toHaveTextContent("11.999 de 12.000 fontes verificadas");
});

test("it goes on counting while other screens are shown", async () => {
  vi.useFakeTimers();
  let unchecked = 800;
  const { api } = showMain({ unread: async () => ({ feeds: {}, folders: {}, unchecked }) });
  const answer = async (next: number) => {
    unchecked = next;
    await announce(api);
    await pass(5000);
  };
  await pass(0);
  await answer(600);
  act(() => goFeeds().click());
  await pass(0);
  expect(screen.getByText("200 of 800 feeds checked")).toBeVisible();
  // All were checked, and then a feed was added, while nobody looked.
  act(() => goHome().click());
  await answer(0);
  await answer(1);
  act(() => goFeeds().click());
  await pass(0);
  expect(screen.getByText("0 of 1 feeds checked")).toBeVisible();
});
