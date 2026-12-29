import { cn } from "cn";
import { memo, type ReactNode, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Line, LineKind, OtherChange, Piece } from "@/api";
import type { Reading } from "./appearance";
import { Header, Sheet } from "./Article";
import { codeLook, headingLook, Scrolling, spaced } from "./blocks/Blocks";
import { type ArticleActions, useDirection } from "./blocks/context";
import type { Changes, Part } from "./changes";
import { pieceLooks, titleLook } from "./looks";
import { OwnWords } from "./OwnWords";
import type { VersionView } from "./useVersions";
import { validArticle } from "./valid";

type Props = { view: Extract<VersionView, { kind: "comparison" }>; reading: Reading; actions: ArticleActions };

/** What changed between two versions, as one text with the words of both. */
export function Comparison({ view: { article: shown, changes, at }, reading, actions }: Props) {
  const { t } = useTranslation();
  // Only what says whose text this is. The rest belongs to the article, or is not drawn here.
  const article = useMemo(() => ({
    ...validArticle(shown), comment: null, episode: null, pageError: null, missing: null, blocks: [], links: [], images: [],
    history: { ...shown.history, count: 0 },
  }), [shown]);
  // Kept while the text size changes, and while one goes through the changes below it.
  const inTitle = changes?.title.some(({ change }) => change === at) ? at : null;
  const title = useMemo(() => {
    if (!changes?.title.some(({ change }) => change !== null)) return undefined;
    return changes.title.map((part, i) => <PartView key={i} part={part} count={changes.count} isCurrent={part.change === inTitle} />);
  }, [changes, inTitle]);
  return (
    <Sheet article={article} reading={reading} actions={actions}>
      <Header article={article} changed={title} />
      {changes === null && <Note>{t("versions.too_different")}</Note>}
      {changes?.hasChangedWords === false && <Note>{t("versions.same_words")}</Note>}
      {!!changes?.count && <Lines changes={changes} at={at} />}
    </Sheet>
  );
}

/** Apart, so that a new text size does not go through every line again. */
const Lines = memo(function Lines({ changes: { body, count }, at }: { changes: Changes; at: number }) {
  return (
    <div className={spaced}>
      {body.map((part, i) => (
        Array.isArray(part) ? <Fold key={i} parts={part} /> : <PartView key={i} part={part} count={count} isCurrent={part.change === at} />
      ))}
    </div>
  );
});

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
  const text = useMemo(() => <LinesView kind={kind} lines={lines} />, [kind, lines]);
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

const levelOf = (kind: LineKind) => (typeof kind === "object" ? kind.heading : null);

function lookOf(kind: LineKind) {
  const level = levelOf(kind);
  if (level !== null) return headingLook(level);
  switch (kind) {
    case "title": return cn(titleLook, "not-first:mt-[0.3em]");
    case "caption": return "text-[0.8em] leading-normal text-muted-foreground";
    case "cell": return "text-[0.82em] leading-normal";
    // Rows of one block of code stay close, also when only some changed.
    case "code": return "[[data-code]+&]:mt-[0.3em]";
    default: return "";
  }
}

/** The hidden words around a change. Asked for once, because a comparison can have thousands of changes. */
type Said = { removed: string; added: string; end: string; lang: string; dir: "ltr" | "rtl" };

function LinesView({ kind, lines }: { kind: LineKind; lines: Line[] }) {
  const { t, i18n } = useTranslation();
  const said: Said = {
    removed: `${t("versions.removed")}: `, added: `${t("versions.added")}: `, end: ` ${t("versions.end")}. `, lang: i18n.language, dir: i18n.dir(),
  };
  if (kind === "code") {
    return (
      // Relative, or the hidden words of a long row would make the whole article scroll sideways.
      <Scrolling as="pre" name="code" dir="ltr" className={cn("relative", codeLook)}>
        <code>{lines.map(({ pieces }, i) => <span key={i} className="block min-h-[1lh]"><Pieces pieces={pieces} said={said} /></span>)}</code>
      </Scrolling>
    );
  }
  return lines.map((line, i) => <LineView key={i} line={line} said={said} />);
}

function LineView({ line: { kind, pieces }, said }: { line: Line; said: Said }) {
  const dir = useDirection({ Text: pieces.map(({ text }) => text).join("") });
  const level = kind === "title" ? 1 : levelOf(kind);
  const text = <Pieces pieces={pieces} said={said} />;
  if (level !== null) {
    const Tag = `h${level}` as "h1";
    return <Tag dir={dir}>{text}</Tag>;
  }
  if (kind === "quote") return <blockquote className="border-s-2 ps-[1.1em] text-muted-foreground"><p dir={dir}>{text}</p></blockquote>;
  return <p dir={dir} className={cn("text-start", kind === "item" && "ms-[1.5em] list-item list-disc", kind === "cell" && "border-b py-[0.6em]")}>{text}</p>;
}

/** The space before a piece stays outside its line and colour. */
function Pieces({ pieces, said }: { pieces: Piece[]; said: Said }) {
  return pieces.map(({ how, text }, i) => {
    if (how === "same") return text;
    const words = text.trimStart() || text;
    const space = text.slice(0, text.length - words.length);
    const before = pieces[i - 1];
    return [space, <Changed key={i} how={how} words={words} said={said} hasGap={!space && !!before && before.how !== "same"} />];
  });
}

/** Many screen readers do not tell these elements, so hidden words do. */
function Changed({ how, words, said, hasGap }: { how: "removed" | "added"; words: string; said: Said; hasGap: boolean }) {
  const Tag = how === "removed" ? "del" : "ins";
  const hidden = { lang: said.lang, dir: said.dir, className: "sr-only select-none" };
  return (
    <Tag data-gap={hasGap || undefined} className={pieceLooks[how]}>
      <bdi {...hidden}>{said[how]}</bdi>{words}<bdi {...hidden}>{said.end}</bdi>
    </Tag>
  );
}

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
