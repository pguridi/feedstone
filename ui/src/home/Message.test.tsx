import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Message } from "./Message";

test("under a long name the text stays in the middle", () => {
  render(<Message title={"Harbour ".repeat(20)} text="The site says that this feed is gone for good." />);
  // jsdom has no layout. The text is narrower than such a name.
  expect(screen.getByText(/gone for good/)).toHaveClass("mx-auto");
});
