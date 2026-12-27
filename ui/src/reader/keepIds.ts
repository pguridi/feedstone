import type { Block, BlockKind } from "@/api";

const kindOf = (kind: BlockKind) => (typeof kind === "string" ? kind : Object.keys(kind)[0]);

/** All words of a block, without the names and addresses around them. */
function wordsOf(kind: BlockKind): string {
  const words: string[] = [];
  JSON.stringify(kind, (key, value: unknown) => {
    if (/^(text|code)$/i.test(key) && typeof value === "string") words.push(value);
    return value;
  });
  return words.join("");
}

/** Two versions of a block, as when a sentence that was cut goes on: half of the shorter is the same. */
function isAlike(a: BlockKind, b: BlockKind): boolean {
  const [one, other] = [wordsOf(a), wordsOf(b)];
  const half = Math.ceil(Math.min(one.length, other.length) / 2);
  return half > 0 && kindOf(a) === kindOf(b) && one.slice(0, half) === other.slice(0, half);
}

/**
 * The blocks of a new version, where those that were there before keep their `id`. React then keeps
 * their elements, and with them the focus, the selection and loaded images.
 */
export function keepIds(before: Block[], after: Block[]): Block[] {
  const positions = new Map<string, number[]>();
  // From the end, so that `pop` gives the first.
  for (let i = before.length - 1; i >= 0; i--) {
    const content = JSON.stringify(before[i]!.kind);
    const same = positions.get(content);
    if (same) same.push(i);
    else positions.set(content, [i]);
  }
  const equal = after.map(({ kind }) => positions.get(JSON.stringify(kind))?.pop());
  const taken = new Set(equal);
  let fresh = before.reduce((most, { id }) => Math.max(most, id), -1) + 1;
  /** Where the old version goes on after the block before. */
  let next = 0;
  return after.map(({ kind }, i) => {
    let at = equal[i];
    if (at === undefined && next < before.length && !taken.has(next) && isAlike(before[next]!.kind, kind)) {
      at = next;
      taken.add(at);
    }
    if (at === undefined) return { id: fresh++, kind };
    next = at + 1;
    return { id: before[at]!.id, kind };
  });
}
