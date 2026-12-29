import type { SampleText } from "./sample-versions";
import { walk } from "./sample-articles";
import type { Block, Comparison, Inline, Line, LineKind, Piece } from "./types";

// A small stand-in for `compare` in core, for texts of a few lines. It gives the same kind of answer.

type Text = { kind: LineKind; words: string; /** Where its links lead. */ sites: string; /** What is raised or lowered. */ script: string };

function read(kind: LineKind, text: Inline[] | string): Text {
  let words = typeof text === "string" ? text : "";
  const sites: string[] = [];
  const script: string[] = [];
  walk(text, (inline) => {
    const { Text, Code, Link, Sub, Sup } = inline as { Text?: string; Code?: string; Link?: { url: string }; Sub?: unknown; Sup?: unknown };
    words += Text ?? Code ?? "";
    if (Link) sites.push(new URL(Link.url).host);
    if (Sub || Sup) script.push(JSON.stringify(inline));
  });
  return { kind, words, sites: sites.join(), script: script.join() };
}

function linesOf(blocks: Block[], paragraph: LineKind = "paragraph"): Text[] {
  return blocks.flatMap(({ kind }): Text[] => {
    if (typeof kind === "string") return [];
    if ("Paragraph" in kind) return [read(paragraph, kind.Paragraph.text)];
    if ("Heading" in kind) return [read({ heading: kind.Heading.level }, kind.Heading.text)];
    if ("List" in kind) return kind.List.items.flatMap((item) => linesOf(item, "item"));
    if ("Quote" in kind) return linesOf(kind.Quote.blocks, "quote");
    if ("Code" in kind) return kind.Code.text.split("\n").map((row) => read("code", row));
    if ("Image" in kind) return kind.Image.caption.length > 0 ? [read("caption", kind.Image.caption)] : [];
    if ("Table" in kind) return kind.Table.rows.flat().map((cell) => read("cell", cell.text));
    if ("Collapsible" in kind) return [read("paragraph", kind.Collapsible.summary), ...linesOf(kind.Collapsible.blocks)];
    return [];
  });
}

/** The longest list of pairs that are the same and in order. */
function common<T>(old: T[], now: T[], isSame: (a: T, b: T) => boolean): [number, number][] {
  const lengths = Array.from({ length: old.length + 1 }, () => new Array<number>(now.length + 1).fill(0));
  for (let i = old.length - 1; i >= 0; i--) {
    for (let j = now.length - 1; j >= 0; j--) {
      lengths[i]![j] = isSame(old[i]!, now[j]!) ? lengths[i + 1]![j + 1]! + 1 : Math.max(lengths[i + 1]![j]!, lengths[i]![j + 1]!);
    }
  }
  const pairs: [number, number][] = [];
  for (let i = 0, j = 0; i < old.length && j < now.length;) {
    if (isSame(old[i]!, now[j]!)) pairs.push([i++, j++]);
    else if (lengths[i + 1]![j]! >= lengths[i]![j + 1]!) i++;
    else j++;
  }
  return pairs;
}

const whole = ({ kind, words }: Text, how: Piece["how"]): Line => ({ kind, pieces: [{ how, text: words }], other: null });

/** The words of two lines, each with the space before it. Null when they have less than a third in common. */
function changedLine(old: Text, now: Text): Line | null {
  if (JSON.stringify(old.kind) !== JSON.stringify(now.kind)) return null;
  const split = ({ words }: Text): string[] => words.match(/\s*\S+/g) ?? [];
  const [before, after] = [split(old), split(now)];
  const same = common(before, after, (a, b) => a.trim() === b.trim());
  const weight = same.reduce((sum, [, j]) => sum + after[j]!.trim().length, 0);
  if (weight * 3 < Math.max(old.words.length, now.words.length)) return null;
  const pieces: Piece[] = [];
  const add = (how: Piece["how"], words: string[]) => {
    const text = words.join("");
    if (!text) return;
    const last = pieces.at(-1);
    if (last?.how === how) last.text += text;
    else pieces.push({ how, text });
  };
  let [i, j] = [0, 0];
  for (const [nextOld, nextNow] of [...same, [before.length, after.length] as const]) {
    add("removed", before.slice(i, nextOld));
    add("added", after.slice(j, nextNow));
    add("same", after.slice(nextNow, nextNow + 1));
    [i, j] = [nextOld + 1, nextNow + 1];
  }
  return { kind: now.kind, pieces, other: old.sites !== now.sites && old.sites && now.sites ? "link_site" : null };
}

function unchanged(old: Text, now: Text): Line {
  const other = old.sites !== now.sites ? "link_site" : old.script !== now.script ? "script" : old.words !== now.words ? "indent" : null;
  return { ...whole(now, "same"), other };
}

export function sampleCompare(from: SampleText, to: SampleText): Comparison {
  const all = ({ title, blocks }: SampleText) => [read("title", title), ...linesOf(blocks)];
  const [old, now] = [all(from), all(to)];
  const key = ({ kind, words }: Text) => JSON.stringify([kind, words.trim()]);
  const lines: Line[] = [];
  let [i, j] = [0, 0];
  for (const [nextOld, nextNow] of [...common(old, now, (a, b) => key(a) === key(b)), [old.length, now.length] as const]) {
    const added = now.slice(j, nextNow);
    for (const line of old.slice(i, nextOld)) {
      const at = added.findIndex((other) => changedLine(line, other));
      if (at < 0) {
        lines.push(whole(line, "removed"));
        continue;
      }
      const [pair, ...before] = added.splice(0, at + 1).reverse();
      lines.push(...before.reverse().map((other) => whole(other, "added")), changedLine(line, pair!)!);
    }
    lines.push(...added.map((line) => whole(line, "added")));
    if (nextOld < old.length) lines.push(unchanged(old[nextOld]!, now[nextNow]!));
    [i, j] = [nextOld + 1, nextNow + 1];
  }
  const length = (pieces: Piece[]) => pieces.reduce((sum, { text }) => sum + text.length, 0);
  const pieces = lines.flatMap((line) => line.pieces);
  const shorter = Math.min(...[old, now].map((text) => text.reduce((sum, { words }) => sum + words.length, 0)));
  if (length(pieces.filter(({ how }) => how === "same")) * 10 < shorter) return { type: "too_different" };
  return { type: "lines", lines, hasChangedWords: pieces.some(({ how }) => how !== "same") };
}
