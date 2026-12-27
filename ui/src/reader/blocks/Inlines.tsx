import type { KeyboardEvent, MouseEvent } from "react";
import type { Inline } from "@/api";
import { visibleAddress } from "./address";
import { useArticle } from "./context";

/** `plain` leaves links out, because a link cannot be inside another. */
export function Inlines({ text, plain = false }: { text: Inline[]; plain?: boolean }) {
  // The position is a good key: an article does not change while it is shown.
  return text.map((inline, i) => <InlineView key={i} inline={inline} plain={plain} />);
}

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
  // Nested ones do not shrink further, or deep nesting would become invisible.
  if ("Sub" in inline) return <sub className="[&_:is(sub,sup)]:text-[1em]"><Inlines text={inline.Sub} plain={plain} /></sub>;
  if ("Sup" in inline) return <sup className="[&_:is(sub,sup)]:text-[1em]"><Inlines text={inline.Sup} plain={plain} /></sup>;
  return plain ? <Inlines text={inline.Link.text} plain /> : <Link {...inline.Link} />;
}

/** It has no `href`: the address stays in Rust, which opens the link by its number. */
function Link({ url, text }: { url: string; text: Inline[] }) {
  const { links, openLink, point } = useArticle();
  const link = links.get(url);
  const address = visibleAddress(url);
  if (link === undefined || address === null) return <Inlines text={text} plain />;

  const open = (event: MouseEvent | KeyboardEvent) => {
    event.preventDefault();
    openLink(link);
  };
  const show = () => point(address);
  const hide = () => point(null);
  return (
    <a
      role="link"
      tabIndex={0}
      aria-description={address}
      className="cursor-pointer rounded-xs text-primary underline decoration-primary/35 underline-offset-[0.2em] hover:decoration-primary"
      onClick={open}
      onKeyDown={(event) => event.key === "Enter" && open(event)}
      onMouseEnter={show}
      onMouseLeave={hide}
      onFocus={show}
      onBlur={hide}
    >
      <Inlines text={text} plain />
    </a>
  );
}
