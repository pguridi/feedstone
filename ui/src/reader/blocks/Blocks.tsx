import { cn } from "cn";
import { AudioLinesIcon, PlayIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Block, Cell } from "@/api";
import { Button } from "@/components/ui/button";
import { OwnWords } from "../OwnWords";
import { useArticle } from "./context";
import { Inlines } from "./Inlines";
import { Picture } from "./Picture";

/** The classes that make a block narrower, only for the outer levels: there is always room for the text. */
const inset = (depth: number, classes: string) => depth < 6 && classes;

export function Blocks({ blocks, depth = 0 }: { blocks: Block[]; depth?: number }) {
  return blocks.map((block) => <BlockView key={block.id} block={block} depth={depth} />);
}

/** Space between blocks, for the element around them. A block with a margin of its own wins. */
export const spaced = "[:where(&>*+*)]:mt-[1em]";

function BlockView({ block, depth }: { block: Block; depth: number }) {
  const { kind } = block;
  if (kind === "Divider") return <hr className="mx-auto my-[2em] w-1/4" />;
  if ("Paragraph" in kind) return <p><Inlines text={kind.Paragraph.text} /></p>;
  if ("Heading" in kind) return <Heading block={block}><Inlines text={kind.Heading.text} /></Heading>;
  if ("List" in kind) {
    const { ordered, items } = kind.List;
    const Tag = ordered ? "ol" : "ul";
    return (
      <Tag className={cn("marker:text-muted-foreground", inset(depth, ordered ? "list-decimal ps-[1.5em]" : "list-disc ps-[1.5em]") || "list-none")}>
        {items.map((item, i) => (
          <li key={i} className="not-first:mt-[0.4em] [:where(&>*+*)]:mt-[0.4em]">
            <Blocks blocks={item} depth={depth + 1} />
          </li>
        ))}
      </Tag>
    );
  }
  if ("Quote" in kind) {
    return (
      <blockquote className={cn(spaced, "text-muted-foreground", inset(depth, "border-s-2 ps-[1.1em]"))}>
        <Blocks blocks={kind.Quote.blocks} depth={depth + 1} />
      </blockquote>
    );
  }
  if ("Code" in kind) {
    return (
      <Scrolling as="pre" name="code" dir="ltr" className="rounded-lg bg-muted p-[1.1em] font-mono text-[0.8em] leading-[1.55]">
        <code>{kind.Code.text}</code>
      </Scrolling>
    );
  }
  if ("Image" in kind) return <Picture {...kind.Image} />;
  if ("Table" in kind) return <Table rows={kind.Table.rows} />;
  if ("Collapsible" in kind) {
    const { summary, blocks } = kind.Collapsible;
    return (
      <details className={cn(spaced, "py-[0.6em]", inset(depth, "rounded-lg border px-[1em]"))}>
        <summary className="cursor-pointer font-medium"><Inlines text={summary} /></summary>
        <Blocks blocks={blocks} depth={depth + 1} />
      </details>
    );
  }
  if ("Audio" in kind) return <Media kind="audio" icon={AudioLinesIcon} />;
  return <Media kind={"YouTube" in kind.Video.src ? "youtube" : "video"} icon={PlayIcon} />;
}

const headingSizes: Record<number, string> = { 2: "text-[1.35em]", 3: "text-[1.15em]" };

function Heading({ block, children }: { block: Block; children: ReactNode }) {
  const level = useArticle().headings.get(block)!;
  const Tag = `h${level}` as "h2";
  return (
    <Tag className={cn("leading-tight font-semibold text-balance not-first:mt-[1.6em]", headingSizes[level])}>
      {children}
    </Tag>
  );
}

/** Wide content that scrolls by itself, also with the keyboard. */
function Scrolling({ as: Tag, name, className, ...props }: ComponentProps<"div"> & { as: "div" | "pre"; name: "code" | "table" }) {
  const { t } = useTranslation();
  return (
    <Tag
      {...(props as object)}
      role="group"
      aria-label={t(`reader.${name}`)}
      tabIndex={0}
      className={cn("overflow-x-auto overscroll-x-contain", className)}
    />
  );
}

function Table({ rows }: { rows: Cell[][] }) {
  return (
    <Scrolling as="div" name="table">
      <table className="w-max min-w-full text-[0.82em] leading-normal">
        <tbody>
          {rows.map((cells, row) => (
            <tr key={row} className="border-b">
              {cells.map((cell, column) => <TableCell key={column} cell={cell} scope={row === 0 ? "col" : "row"} />)}
            </tr>
          ))}
        </tbody>
      </table>
    </Scrolling>
  );
}

function TableCell({ cell: { header, text }, scope }: { cell: Cell; scope: "col" | "row" }) {
  const Tag = header ? "th" : "td";
  return (
    <Tag
      scope={header ? scope : undefined}
      className={cn("max-w-[36ch] py-[0.6em] pe-[1.6em] text-start align-top", header && "font-semibold")}
    >
      <Inlines text={text} />
    </Tag>
  );
}

function Media({ kind, icon: Icon }: { kind: "audio" | "video" | "youtube"; icon: typeof PlayIcon }) {
  const { t } = useTranslation();
  return (
    <OwnWords className="flex flex-wrap items-center gap-3 rounded-lg border px-4 py-3 font-sans text-sm">
      <Icon aria-hidden className="size-4 text-muted-foreground" />
      <span className="me-auto font-medium">{t(`reader.${kind}`)}</span>
      <OpenOriginal />
    </OwnWords>
  );
}

export function OpenOriginal() {
  const { t } = useTranslation();
  const { hasOriginal, openOriginal } = useArticle();
  if (!hasOriginal) return null;
  return <Button variant="outline" size="sm" onClick={openOriginal}>{t("reader.openOriginal")}</Button>;
}
