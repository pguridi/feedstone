import type { Block } from "@/api";

/** Two versions of a block, as when a sentence that was cut goes on: half of the shorter is the same. */
function isAlike(a: string, b: string) {
  const half = Math.min(a.length, b.length) / 2;
  let same = 0;
  while (same < half && a[same] === b[same]) same++;
  return same >= half;
}

/**
 * The blocks of a new version, where those that were there before keep their `id`. React then keeps
 * their elements, and with them the focus, the selection and loaded images.
 */
export function keepIds(before: Block[], after: Block[]): Block[] {
  const old = before.map(({ id, kind }) => ({ id, content: JSON.stringify(kind), used: false }));
  const positions = new Map<string, number[]>();
  old.forEach(({ content }, i) => {
    const same = positions.get(content);
    if (same) same.push(i);
    else positions.set(content, [i]);
  });
  // Reversed, because the first is then cheap to take.
  positions.forEach((same) => same.reverse());

  let fresh = old.reduce((most, { id }) => Math.max(most, id), -1) + 1;
  const contents = after.map(({ kind }) => JSON.stringify(kind));
  const equal = contents.map((content) => {
    const i = positions.get(content)?.pop();
    if (i !== undefined) old[i]!.used = true;
    return i;
  });
  /** Where the old version goes on after the block before. */
  let next = 0;
  return after.map(({ kind }, i) => {
    let at = equal[i];
    const candidate = old[next];
    if (at === undefined && candidate && !candidate.used && isAlike(candidate.content, contents[i]!)) {
      candidate.used = true;
      at = next;
    }
    if (at === undefined) return { id: fresh++, kind };
    next = at + 1;
    return { id: old[at]!.id, kind };
  });
}
