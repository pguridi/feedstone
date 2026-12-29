import { cn } from "cn";
import { memo, type ReactNode, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Line, LineKind, OtherChange, Piece } from "@/api";
import type { Reading } from "./appearance";
import { Header, Sheet } from "./Article";
import { headingSizes, Scrolling, spaced } from "./blocks/Blocks";
import { type ArticleActions, useDirection } from "./blocks/context";
import type { Part } from "./changes";
import { pieceLooks } from "./looks";
import { OwnWords } from "./OwnWords";
import type { VersionView } from "./useVersions";

type Props = { view: Extract<VersionView, { kind: "comparison" }>; reading: Reading; actions: ArticleActions };

/** What changed between two versions, as one text with the words of both. */
export function Comparison({ view: { article: shown, changes, at }, reading, actions }: Props) {
  const { t } = useTranslation();
  // Only what says whose text this is. The rest belongs to the article.
  const article = useMemo(() => ({
    ...shown, comment: null, episode: null, pageError: null, missing: null,
    history: { ...shown.history, count: 0 },
  }), [shown]);
  const show = (part: Part, i: number) => <PartView key={i} part={part} count={changes!.count} isCurrent={part.change === at} />;
  const isTitleChanged = changes?.title.some(({ change }) => change !== null);
  return (
    <Sheet article={article} reading={reading} actions={actions}>
      <Header article={article} changed={isTitleChanged ? changes!.title.map(show) : undefined} />
      {changes === null && <Note>{t("versions.too_different")}</Note>}
      {changes?.hasChangedWords === false && <Note>{t("versions.same_words")}</Note>}
      {!!changes?.count && (
        <div className={spaced}>
          {changes.body.map((part, i) => (Array.isArray(part) ? <Fold key={i} parts={part} /> : show(part, i)))}
        </div>
      )}
    </Sheet>
  );
}

const Note = ({ children }: { children: ReactNode }) => (
  <OwnWords className="mb-[2em] font-sans text-sm text-muted-foreground"><p>{children}</p></OwnWords>
);

/** Paragraphs without changes behind a button. */
const Fold = memo(function Fold({ parts }: { parts: Part[] }) {
  const { t } = useTranslation();
  const [isOpen, setOpen] = useState(false);
  return (
    <>
      <OwnWords className="font-sans">
        <button
          type="button"
          aria-expanded={isOpen}
          onClick={() => setOpen(!isOpen)}
          className="w-full rounded-xs border-y border-dashed py-1.5 text-[13px] text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
        >
          {t("versions.same", { count: parts.length })}
        </button>
      </OwnWords>
      {isOpen && parts.map((part, i) => <PartView key={i} part={part} count={0} isCurrent={false} />)}
    </>
  );
});

const PartView = memo(function PartView({ part: { lines, change }, count, isCurrent }: { part: Part; count: number; isCurrent: boolean }) {
  const { t } = useTranslation();
  const { kind } = lines[0]!;
  const text = <LinesView kind={kind} lines={lines} />;
  const isCode = kind === "code" || undefined;
  if (change === null) return <div data-code={isCode} className={lookOf(kind)}>{text}</div>;
  return (
    <div
      role="group"
      aria-label={t("versions.change", { at: change + 1, count })}
      aria-current={isCurrent || undefined}
      tabIndex={-1}
      data-change={change}
      data-code={isCode}
      className={cn(
        "relative outline-none",
        isCurrent && "before:absolute before:inset-y-0 before:-start-6 before:w-0.5 before:rounded-full before:bg-primary",
        lookOf(kind),
      )}
    >
      {/* As high as the first line. */}
      <span aria-hidden data-sign={signOf(lines)} className="absolute -start-5 top-0 in-data-code:top-[0.45em] flex h-[1lh] w-4 items-center justify-center text-muted-foreground after:font-sans after:text-[15px] after:font-semibold after:content-[attr(data-sign)]" />
      {text}
      <Others lines={lines} />
    </div>
  );
});

/** Whether the words of a change were all removed, all added, or neither. */
function signOf(lines: Line[]) {
  const hows = new Set(lines.flatMap(({ pieces }) => pieces.map(({ how }) => how)));
  if (hows.size !== 1 || hows.has("same")) return "±";
  return hows.has("removed") ? "−" : "+";
}

const levelOf = (kind: LineKind) => (typeof kind === "object" ? Math.min(Math.max(kind.heading, 2), 6) : null);

function lookOf(kind: LineKind) {
  const level = levelOf(kind);
  if (level !== null) return cn("leading-tight font-semibold not-first:mt-[1.6em]", headingSizes[level]);
  switch (kind) {
    case "title": return "text-[1.75em] leading-[1.18] font-semibold not-first:mt-[0.3em]";
    case "caption": return "text-[0.8em] leading-normal text-muted-foreground";
    case "cell": return "text-[0.82em] leading-normal";
    // Rows of one block of code stay close, also when only some changed.
    case "code": return "[[data-code]+&]:mt-[0.3em]";
    default: return "";
  }
}

function LinesView({ kind, lines }: { kind: LineKind; lines: Line[] }) {
  if (kind === "code") {
    return (
      // Relative, or the hidden words of a long row would make the whole article scroll sideways.
      <Scrolling as="pre" name="code" dir="ltr" className="relative rounded-lg bg-muted p-[1.1em] font-mono text-[0.8em] leading-[1.55]">
        <code>{lines.map(({ pieces }, i) => <span key={i} className="block min-h-[1lh]"><Pieces pieces={pieces} /></span>)}</code>
      </Scrolling>
    );
  }
  return lines.map((line, i) => <LineView key={i} line={line} />);
}

function LineView({ line: { kind, pieces } }: { line: Line }) {
  const dir = useDirection({ Text: pieces.map(({ text }) => text).join("") });
  const level = kind === "title" ? 1 : levelOf(kind);
  const text = <Pieces pieces={pieces} />;
  if (level !== null) {
    const Tag = `h${level}` as "h1";
    return <Tag dir={dir}>{text}</Tag>;
  }
  if (kind === "quote") return <blockquote className="border-s-2 ps-[1.1em] text-muted-foreground"><p dir={dir}>{text}</p></blockquote>;
  return <p dir={dir} className={cn("text-start", kind === "item" && "ms-[1.5em] list-item list-disc", kind === "cell" && "border-b py-[0.6em]")}>{text}</p>;
}

/** The space before a piece stays outside its line and colour. */
function Pieces({ pieces }: { pieces: Piece[] }) {
  return pieces.map(({ how, text }, i) => {
    if (how === "same") return text;
    const words = text.trimStart() || text;
    const space = text.slice(0, text.length - words.length);
    const before = pieces[i - 1];
    return [space, <Changed key={i} how={how} words={words} hasGap={!space && !!before && before.how !== "same"} />];
  });
}

/** Many screen readers do not tell these elements, so hidden words do. */
function Changed({ how, words, hasGap }: { how: "removed" | "added"; words: string; hasGap: boolean }) {
  const { t } = useTranslation();
  const Tag = how === "removed" ? "del" : "ins";
  return (
    <Tag data-gap={hasGap || undefined} className={pieceLooks[how]}>
      <Hidden>{`${t(`versions.${how}`)}: `}</Hidden>{words}<Hidden>{` ${t("versions.end")}. `}</Hidden>
    </Tag>
  );
}

const Hidden = ({ children }: { children: string }) => <OwnWords as="bdi" className="sr-only select-none">{children}</OwnWords>;

const others = { link_site: "versions.link_site", script: "versions.script", indent: "versions.indent" } as const satisfies Record<OtherChange, string>;

/** What the words do not show. */
function Others({ lines }: { lines: Line[] }) {
  const { t } = useTranslation();
  // One that this version does not know has no text.
  const keys = new Set(lines.flatMap(({ other }) => (other && others[other]) ?? []));
  if (keys.size === 0) return null;
  return (
    <OwnWords className="mt-1 font-sans text-[13px] leading-normal font-normal text-muted-foreground">
      {[...keys].map((key) => <p key={key}>{t(key)}</p>)}
    </OwnWords>
  );
}
