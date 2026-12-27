import { fireEvent, waitFor } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { ready, selectedRow, setUpBrowser, showMain } from "../home/testing";

setUpBrowser();
afterEach(() => document.querySelector("body > input")?.remove());

test("Cmd or Ctrl with Z in a field belongs to the field", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  await user.keyboard("e");
  const field = document.body.appendChild(document.createElement("input"));
  field.focus();
  // Not prevented, so the browser undoes the typing.
  expect(fireEvent.keyDown(field, { key: "z", ctrlKey: true })).toBe(true);
  expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  field.remove();
  fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
  await waitFor(() => expect(selectedRow()).toHaveTextContent(cards[0]!.title));
});

test("the menu opens from a field", async () => {
  const { api } = showMain();
  await ready(api);
  const field = document.body.appendChild(document.createElement("input"));
  field.focus();
  expect(fireEvent.keyDown(field, { key: "k", ctrlKey: true })).toBe(false);
});

test("Shift with a key does nothing, but capitals from Caps Lock work", async () => {
  const { api, user } = showMain();
  const cards = await ready(api);
  fireEvent.keyDown(document.body, { key: "J", shiftKey: true });
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
  fireEvent.keyDown(document.body, { key: "J" });
  expect(selectedRow()).toHaveTextContent(cards[1]!.title);
  await user.keyboard("e");
  fireEvent.keyDown(document.body, { key: "z", ctrlKey: true, shiftKey: true });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(selectedRow()).toHaveTextContent(cards[2]!.title);
});

test("arrows move in the list only without a modifier", async () => {
  const { api } = showMain();
  const cards = await ready(api);
  fireEvent.keyDown(selectedRow()!, { key: "ArrowDown", ctrlKey: true });
  fireEvent.keyDown(selectedRow()!, { key: "ArrowDown", metaKey: true });
  fireEvent.keyDown(selectedRow()!, { key: "ArrowDown", shiftKey: true });
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
  fireEvent.keyDown(selectedRow()!, { key: "ArrowDown" });
  expect(selectedRow()).toHaveTextContent(cards[1]!.title);
});

test("keys do nothing while text is being composed", async () => {
  const { api } = showMain();
  const cards = await ready(api);
  fireEvent.keyDown(document.body, { key: "j", isComposing: true });
  expect(selectedRow()).toHaveTextContent(cards[0]!.title);
});
