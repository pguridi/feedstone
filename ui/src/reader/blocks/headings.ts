import type { Block } from "@/api";
import { visitBlocks } from "./visit";

/**
 * The level to show each heading at. They start below `top`, which is 1 for the title of the article, and
 * no level is skipped on the way down, whatever the page did.
 */
export function headingLevels(blocks: Block[], top = 1): Map<Block, number> {
  const levels = new Map<Block, number>();
  // The original levels of the headings above the current one.
  const above: number[] = [];
  visitBlocks(blocks, (block) => {
    const { kind } = block;
    if (typeof kind === "string" || !("Heading" in kind)) return;
    const { level } = kind.Heading;
    while (above.length > 0 && above.at(-1)! >= level) above.pop();
    above.push(level);
    levels.set(block, Math.min(above.length + top, 6));
  });
  return levels;
}
