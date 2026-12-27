import { expect, test } from "vitest";
import type { Block } from "@/api";
import { block, p, text } from "../testing";
import { headingLevels } from "./headings";

const heading = (level: number) => block({ Heading: { level, text: [text("x")] } });
const shown = (blocks: Block[]) => [...headingLevels(blocks).values()];

test.each([
  ["a level of their own is kept", [2, 3, 2], [2, 3, 2]],
  ["a second title goes below the title", [1, 2, 1], [2, 3, 2]],
  ["skipped levels are closed", [1, 4, 6, 4], [2, 3, 4, 3]],
  ["an article that starts low starts at 2", [4, 4, 5], [2, 2, 3]],
  ["a higher heading after a lower one", [3, 2, 3], [2, 2, 3]],
  ["the lowest is 6", [1, 2, 3, 4, 5, 6], [2, 3, 4, 5, 6, 6]],
])("%s", (_name, levels, expected) => {
  expect(shown(levels.map(heading))).toEqual(expected);
});

test("nested headings follow the ones around them", () => {
  const blocks = [
    heading(1),
    block({ Quote: { blocks: [p(text("x")), heading(5)] } }),
    block({ List: { ordered: false, items: [[heading(5)], [heading(6)]] } }),
    block({ Collapsible: { summary: [], blocks: [heading(2)] } }),
  ];
  expect(shown(blocks)).toEqual([2, 3, 3, 4, 3]);
});
