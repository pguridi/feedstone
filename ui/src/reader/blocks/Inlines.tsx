import { cn } from "cn";
import { type ElementType, type HTMLAttributes, type KeyboardEvent, type MouseEvent, type ReactNode, useState } from "react";
import { createPortal } from "react-dom";
import type { Inline } from "@/api";
import { visibleAddress } from "./address";
import { useArticle, useDirection } from "./context";

/** An element for a whole text, in the direction of that text. Lists would pin it to their own side. */
export function Texts({ as: Tag, text, className, ...props }: HTMLAttributes<HTMLElement> & { as: ElementType; text: Inline[] }) {
  return <Tag dir={useDirection(text)} className={cn("text-start", className)} {...props}><Inlines text={text} /></Tag>;
}

/** `plain` leaves links out, because a link cannot be inside another. */
function Inlines({ text, plain = false }: { text: Inline[]; plain?: boolean }) {
  // By position: a link takes its address from its content, also when the article is loaded again.
  return text.map((inline, i) => <InlineView key={i} inline={inline} plain={plain} />);
}

/** Inner ones do not shrink, and from the third on do not move, or deep nesting would cover other text. */
const nested = "[&_:is(sub,sup)]:text-[1em] [&_:is(sub,sup)_:is(sub,sup)]:static";

function InlineView({ inline, plain }: { inline: Inline; plain: boolean }) {
  if (inline === "LineBreak") return <br />;
  if ("Text" in inline) return inline.Text;
  if ("Strong" in inline) {
    return <strong className="font-semibold"><Inlines text={inline.Strong} plain={plain} /></strong>;
  }
  if ("Emphasis" in inline) return <em><Inlines text={inline.Emphasis} plain={plain} /></em>;
  if ("Code" in inline) {
    return (
      <code className="rounded-sm bg-muted box-decoration-clone px-[0.3em] py-[0.1em] font-mono text-[0.86em]">
        {inline.Code}
      </code>
    );
  }
  if ("Sub" in inline) return <sub className={nested}><Inlines text={inline.Sub} plain={plain} /></sub>;
  if ("Sup" in inline) return <sup className={nested}><Inlines text={inline.Sup} plain={plain} /></sup>;
  return plain ? <Inlines text={inline.Link.text} plain /> : <Link {...inline.Link} />;
}

/** Whether there is anything to see, and not only spaces and characters without a shape. */
const isVisible = (text: Inline[]): boolean =>
  text.some((inline) => {
    if (inline === "LineBreak") return false;
    const [value] = Object.values(inline) as [string | Inline[] | { text: Inline[] }];
    if (typeof value === "string") return /[^\s\p{C}\p{Default_Ignorable_Code_Point}]/u.test(value);
    return isVisible(Array.isArray(value) ? value : value.text);
  });

function Link({ url, text }: { url: string; text: Inline[] }) {
  const { links, version, openLink } = useArticle();
  const link = links.get(url);
  const address = visibleAddress(url);
  if (link === undefined || address === null || !isVisible(text)) return <Inlines text={text} plain />;
  return <OpenLink address={address} onOpen={() => openLink(link, url, version)}><Inlines text={text} plain /></OpenLink>;
}

/**
 * It has no `href`: Rust opens the link by its number, which `onOpen` asks for. It shows its own address, so that this is
 * always the one that opens, also when the article changes under the mouse.
 */
export function OpenLink({ address, onOpen, children }: { address: string; onOpen: () => void; children: ReactNode }) {
  const { point } = useArticle();
  const [corner, showIn] = useState<HTMLElement | null>(null);

  const onMouse = ({ movementX, movementY }: MouseEvent) =>
    point("mouse", showIn, movementX === 0 && movementY === 0);
  const onClick = (event: MouseEvent) => {
    event.preventDefault();
    onOpen();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Enter") return;
    event.preventDefault();
    // People see where they go before they go. A key that is held down repeats the same press.
    if (!corner) point("focus", showIn);
    else if (!event.repeat) onOpen();
  };
  return (
    <a
      role="link"
      tabIndex={0}
      aria-description={address}
      className="cursor-pointer rounded-xs text-primary underline decoration-primary/35 underline-offset-[0.2em] hover:decoration-primary"
      onClick={onClick}
      onKeyDown={onKeyDown}
      onMouseEnter={onMouse}
      onMouseMove={onMouse}
      onMouseLeave={() => point("mouse", null)}
      onFocus={() => point("focus", showIn)}
      onBlur={() => point("focus", null)}
    >
      {children}
      {corner && createPortal(<p className="break-all">{address}</p>, corner)}
    </a>
  );
}
