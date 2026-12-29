import { render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { Message } from "./Message";
import { resize, setUpBrowser } from "./testing";

setUpBrowser();

test("under a long name the text stays in the middle", () => {
  render(<Message title={"Harbour ".repeat(20)} text="The site says that this feed is gone for good." />);
  // jsdom has no layout. The text is narrower than such a name.
  expect(screen.getByText(/gone for good/)).toHaveClass("mx-auto");
});

test("a message is a stop for Tab only while it has more than fits, so that the keys can scroll it", async () => {
  const height = vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(336);
  const { container, rerender } = render(<Message title="Search" text="Finds words" />);
  const box = container.firstElementChild!;
  await resize({ window: 336 });
  expect(box).not.toHaveAttribute("tabindex");
  height.mockReturnValue(560);
  await resize({ window: 336 });
  expect(box).toHaveAttribute("tabindex", "0");
  expect(screen.getByRole("region", { name: "Search" })).toBe(box);
  // Without a title the text is its name.
  rerender(<Message text="Finds words" />);
  expect(screen.getByRole("region", { name: "Finds words" })).toBe(box);
  await resize({ window: 560 });
  expect(screen.queryByRole("region")).toBeNull();
  expect(box).not.toHaveAttribute("tabindex");
});
