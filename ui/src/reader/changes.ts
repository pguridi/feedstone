import type { Comparison, Line } from "@/api";
import { levelsBelow } from "./blocks/headings";

/** Lines that are shown together: one, or rows of code or cells in a row that all changed or all stayed. */
export type Part = {
  lines: Line[];
  /** The number of the change, from 0. `null` when nothing changed. */
  change: number | null;
};

/** What a comparison shows, from top to bottom. */
export type Changes = {
  /** Two when it is another title. */
  title: Part[];
  /** An array stands for parts without changes that are folded. */
  body: (Part | Part[])[];
  count: number;
  hasChangedWords: boolean;
};

/** Fewer paragraphs are shown, because a button would take their place. */
const FOLDED = 3;

const isChanged = ({ pieces, other }: Line) => other !== null || pieces.some(({ how }) => how !== "same");

function partsOf(lines: Line[]): Part[] {
  const parts: Part[] = [];
  let changes = 0;
  for (const line of lines) {
    const changed = isChanged(line);
    const last = parts.at(-1);
    const goesOn = (line.kind === "code" || line.kind === "cell") && last?.lines[0]!.kind === line.kind;
    if (goesOn && (last.change !== null) === changed) last.lines.push(line);
    else parts.push({ lines: [line], change: changed ? changes++ : null });
  }
  return parts;
}

/** Folds what did not change, except for one part beside each change. */
function fold(parts: Part[]): Changes["body"] {
  const isChange = (part?: Part) => part !== undefined && part.change !== null;
  const body: (Part | Part[])[] = [];
  parts.forEach((part, i) => {
    const last = body.at(-1);
    if (isChange(parts[i - 1]) || isChange(part) || isChange(parts[i + 1])) body.push(part);
    else if (Array.isArray(last)) last.push(part);
    else body.push([part]);
  });
  return body.flatMap((part): Changes["body"] => (Array.isArray(part) && part.length < FOLDED ? part : [part]));
}

export function changesIn({ lines, hasChangedWords }: Extract<Comparison, { type: "lines" }>): Changes {
  // The title stands above the facts of the article, wherever the comparison has the old one.
  const isTitle = ({ kind }: Line) => kind === "title";
  const levelOf = levelsBelow();
  const body = lines.filter((line) => !isTitle(line)).map((line): Line => (
    typeof line.kind === "object" ? { ...line, kind: { heading: levelOf(line.kind.heading) } } : line
  ));
  const parts = partsOf([...lines.filter(isTitle), ...body]);
  const titles = parts.filter(({ lines }) => isTitle(lines[0]!));
  return {
    title: titles,
    body: fold(parts.slice(titles.length)),
    count: parts.filter(({ change }) => change !== null).length,
    hasChangedWords,
  };
}
