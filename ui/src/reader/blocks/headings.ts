import type { Block } from "@/api";

/**
 * The level to show each heading at. The title is 1, so the article starts at 2, and no level is
 * skipped on the way down, whatever the page did.
 */
export function headingLevels(blocks: Block[]): Map<Block, number> {
  const levels = new Map<Block, number>();
  // The original levels of the headings above the current one.
  const above: number[] = [];
  const visit = (block: Block) => {
    const { kind } = block;
    if (typeof kind === "string") return;
    if ("Heading" in kind) {
      const { level } = kind.Heading;
      while (above.length > 0 && above.at(-1)! >= level) above.pop();
      above.push(level);
      levels.set(block, Math.min(above.length + 1, 6));
    } else if ("List" in kind) kind.List.items.forEach((item) => item.forEach(visit));
    else if ("Quote" in kind) kind.Quote.blocks.forEach(visit);
    else if ("Collapsible" in kind) kind.Collapsible.blocks.forEach(visit);
  };
  blocks.forEach(visit);
  return levels;
}
