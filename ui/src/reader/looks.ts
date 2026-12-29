/** Removed and added words: first by a line through or below them, and only then by a colour. */
export const pieceLooks = {
  removed: "rounded-xs bg-removed-soft box-decoration-clone px-px text-removed line-through decoration-1",
  added: "rounded-xs bg-added-soft box-decoration-clone px-px text-added underline decoration-2 underline-offset-3 data-gap:ms-[0.15em]",
};

/**
 * The title of an article, in a container. In a narrow one a word can be wider than the line, and would
 * break anywhere, also before its last letter. A wide one has room for it, and needs no hyphens.
 */
export const titleLook = "text-[1.75em] leading-[1.18] font-semibold @max-[20em]:hyphens-auto";
