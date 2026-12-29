import { cn } from "cn";
import { AudioLinesIcon, PlayIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Block, Cell, Inline } from "@/api";
import { Button } from "@/components/ui/button";
import { useMaybePlayer } from "@/player/context";
import { PlayButton } from "@/player/PlayButton";
import { Video } from "@/player/Video";
import { OwnWords } from "../OwnWords";
import { useArticle, useDirection } from "./context";
import { Texts } from "./Inlines";
import { Picture } from "./Picture";

/** The classes that make a block narrower, only for the outer levels: there is always room for the text. */
const inset = (depth: number, classes: string) => depth < 6 && classes;

/** `listed` for the blocks directly in a list item. */
export function Blocks({ blocks, depth = 0, listed = false }: { blocks: Block[]; depth?: number; listed?: boolean }) {
  // The article can be loaded again while it is shown: see `keepIds`.
  return blocks.map((block) => <BlockView key={block.id} block={block} depth={depth} listed={listed} />);
}

/** Space between blocks, for the element around them. A block with a margin of its own wins. */
export const spaced = "[:where(&>*+*)]:mt-[1em]";

function BlockView({ block, depth, listed }: { block: Block; depth: number; listed: boolean }) {
  const { kind } = block;
  if (kind === "Divider") return <hr className="mx-auto my-[2em] w-1/4" />;
  if ("Paragraph" in kind) {
    const { text } = kind.Paragraph;
    // WebKit puts the number of an item on the side where its paragraph starts, away from the text.
    // With the direction inside, both stay on the side of the list.
    return listed ? <p><Texts as="bdi" text={text} /></p> : <Texts as="p" text={text} />;
  }
  if ("Heading" in kind) return <Heading block={block} text={kind.Heading.text} />;
  if ("List" in kind) return <List {...kind.List} depth={depth} />;
  if ("Quote" in kind) {
    return (
      <blockquote className={cn(spaced, "text-muted-foreground", inset(depth, "border-s-2 ps-[1.1em]"))}>
        <Blocks blocks={kind.Quote.blocks} depth={depth + 1} />
      </blockquote>
    );
  }
  if ("Code" in kind) {
    return (
      <Scrolling as="pre" name="code" dir="ltr" className={codeLook}>
        <code>{kind.Code.text}</code>
      </Scrolling>
    );
  }
  if ("Image" in kind) return <Picture key={kind.Image.src} {...kind.Image} />;
  if ("Table" in kind) return <Table rows={kind.Table.rows} />;
  if ("Collapsible" in kind) {
    const { summary, blocks } = kind.Collapsible;
    return (
      <details className={cn(spaced, "py-[0.6em]", inset(depth, "rounded-lg border px-[1em]"))}>
        <Texts as="summary" text={summary} className="cursor-pointer font-medium" />
        <Blocks blocks={blocks} depth={depth + 1} />
      </details>
    );
  }
  if ("Audio" in kind) return <Media block={block} kind="audio" icon={AudioLinesIcon} />;
  return <Media block={block} kind={"YouTube" in kind.Video.src ? "youtube" : "video"} icon={PlayIcon} />;
}

/** Its numbers and bullets are on the side where most of its text starts. */
function List({ ordered, items, depth }: { ordered: boolean; items: Block[][]; depth: number }) {
  const Tag = ordered ? "ol" : "ul";
  return (
    <Tag
      dir={useDirection(items)}
      className={cn("marker:text-muted-foreground", inset(depth, ordered ? "list-decimal ps-[1.5em]" : "list-disc ps-[1.5em]") || "list-none")}
    >
      {items.map((item, i) => (
        <li key={i} className="not-first:mt-[0.4em] [:where(&>*+*)]:mt-[0.4em]">
          <Blocks blocks={item} depth={depth + 1} listed />
        </li>
      ))}
    </Tag>
  );
}

const headingSizes: Record<number, string> = { 2: "text-[1.35em]", 3: "text-[1.15em]" };
export const headingLook = (level: number) => cn("leading-tight font-semibold not-first:mt-[1.6em]", headingSizes[level]);
export const codeLook = "rounded-lg bg-muted p-[1.1em] font-mono text-[0.8em] leading-[1.55]";

function Heading({ block, text }: { block: Block; text: Inline[] }) {
  const level = useArticle().headings.get(block)!;
  return (
    <Texts
      as={`h${level}` as "h2"}
      text={text}
      className={cn("text-balance", headingLook(level))}
    />
  );
}

/** Wide content that scrolls by itself, also with the keyboard. */
export function Scrolling({ as: Tag, name, className, ...props }: ComponentProps<"div"> & { as: "div" | "pre"; name: "code" | "table" }) {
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
  return (
    <Texts
      as={header ? "th" : "td"}
      text={text}
      {...(header && { scope })}
      className={cn("max-w-[36ch] py-[0.6em] pe-[1.6em] align-top", header && "font-semibold")}
    />
  );
}

function Media({ block, kind, icon: Icon }: { block: Block; kind: "audio" | "video" | "youtube"; icon: typeof PlayIcon }) {
  const { t } = useTranslation();
  const player = useMaybePlayer();
  const track = useArticle().tracks.get(block);
  const row = (action?: ReactNode) => (
    <OwnWords className="flex flex-wrap items-center gap-3 rounded-lg border px-4 py-3 font-sans text-sm @max-narrow:px-2">
      <Icon aria-hidden className="size-4 text-muted-foreground" />
      <span className="me-auto font-medium">
        {typeof track?.place === "number" ? t("player.audio_number", { number: track.place }) : t(`reader.${kind}`)}
      </span>
      {action}
      <OpenOriginal />
    </OwnWords>
  );
  if (!player || !track) return row();
  if (kind === "audio") return row(<PlayButton player={player} track={track} />);
  return <Video player={player} track={track} row={row} />;
}

export function OpenOriginal() {
  const { t } = useTranslation();
  const { hasOriginal, openOriginal } = useArticle();
  if (!hasOriginal) return null;
  return <Button variant="outline" size="sm" wraps onClick={openOriginal}>{t("reader.openOriginal")}</Button>;
}
