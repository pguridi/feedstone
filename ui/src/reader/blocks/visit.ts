import type { Block } from "@/api";

/** Calls `visit` for each block in the order of reading, also for those inside other blocks. */
export function visitBlocks(blocks: Block[], visit: (block: Block) => void) {
  for (const block of blocks) {
    visit(block);
    const { kind } = block;
    if (typeof kind === "string") continue;
    if ("List" in kind) kind.List.items.forEach((item) => visitBlocks(item, visit));
    else if ("Quote" in kind) visitBlocks(kind.Quote.blocks, visit);
    else if ("Collapsible" in kind) visitBlocks(kind.Collapsible.blocks, visit);
  }
}
