import { expect, test } from "vitest";
import type { Block } from "@/api";
import { keepIds } from "./keepIds";

const paragraphs = (...texts: string[]): Block[] =>
  texts.map((text, id) => ({ id, kind: { Paragraph: { text: [{ Text: text }] } } }));
const ids = (before: Block[], after: Block[]) => keepIds(before, after).map(({ id }) => id);
const long = "A sentence that is long enough to be known again";

test.each([
  ["the same", ["a", "b"], ["a", "b"], [0, 1]],
  ["new ones before and between", ["a", "b"], ["x", "a", "y", "b"], [2, 0, 3, 1]],
  ["one gone", ["a", "b", "c"], ["a", "c"], [0, 2]],
  ["the same text twice", ["a", "a"], ["a", "a", "a"], [0, 1, 2]],
  ["another short text in its place", ["Read more"], ["Yesterday"], [1]],
  ["a last one that goes on", ["a", `${long}…`], ["x", "a", `${long}, and goes on for much longer.`], [2, 0, 1]],
])("%s", (_name, before, after, expected) => {
  expect(ids(paragraphs(...before), paragraphs(...after))).toEqual(expected);
});

test("a block of another kind is another block", () => {
  expect(ids(paragraphs(long), [{ id: 0, kind: { Code: { language: null, text: long } } }])).toEqual([1]);
});
