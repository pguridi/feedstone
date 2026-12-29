/** Removed and added words: first by a line through or below them, and only then by a colour. */
export const pieceLooks = {
  removed: "rounded-xs bg-removed-soft box-decoration-clone px-px text-removed line-through decoration-1",
  // Where both stand without a space, a gap keeps them apart.
  added: "rounded-xs bg-added-soft box-decoration-clone px-px text-added underline decoration-2 underline-offset-3 [del+&]:ms-[0.15em]",
};
