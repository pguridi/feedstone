import type { Block } from "@/api";
import { visitBlocks } from "./visit";

/**
 * Gives the level to show each heading at, asked in their order. They start below `top`, which is 1 for the
 * title of the article, and no level is skipped on the way down, whatever the page did.
 */
export function levelsBelow(top = 1): (level: number) => number {
  // The original levels of the headings above the current one.
  const above: number[] = [];
  return (level) => {
    while (above.length > 0 && above.at(-1)! >= level) above.pop();
    above.push(level);
    return Math.min(above.length + top, 6);
  };
}

/** The level to show each heading at. */
export function headingLevels(blocks: Block[], top = 1): Map<Block, number> {
  const levels = new Map<Block, number>();
  const levelOf = levelsBelow(top);
  visitBlocks(blocks, (block) => {
    const { kind } = block;
    if (typeof kind === "string" || !("Heading" in kind)) return;
    levels.set(block, levelOf(kind.Heading.level));
  });
  return levels;
}
