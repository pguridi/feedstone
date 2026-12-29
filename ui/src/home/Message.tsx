import { type ReactNode, useId, useLayoutEffect, useRef, useState } from "react";

/**
 * Says what happened when there is no list to show, and what to do about it. The title can be a name from
 * outside. It stands in the middle, and scrolls when it does not fit.
 */
export function Message({ title, text, isAlert, isStatus, children }: {
  title?: string | null;
  text: string;
  isAlert?: boolean;
  isStatus?: boolean;
  children?: ReactNode;
}) {
  const nameId = useId();
  const box = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [scrolls, setScrolls] = useState(false);
  useLayoutEffect(() => {
    const observer = new ResizeObserver(() => setScrolls(box.current!.scrollHeight > box.current!.clientHeight));
    observer.observe(box.current!);
    observer.observe(content.current!);
    return () => observer.disconnect();
  }, []);
  return (
    // The keys can only scroll what can have the focus, and that needs a name.
    <div
      ref={box}
      {...(scrolls && { tabIndex: 0, role: "region", "aria-labelledby": nameId })}
      className="@container flex h-full overflow-y-auto"
    >
      <div ref={content} className="m-auto grid min-w-0 justify-items-center gap-1.5 p-8 text-center @max-[16rem]:px-4">
        <div role={isAlert ? "alert" : isStatus ? "status" : undefined} className="min-w-0">
          {title && <p id={nameId} dir="auto" className="line-clamp-3 text-[0.9375rem] font-semibold wrap-anywhere">{title}</p>}
          <p id={title ? undefined : nameId} className="mx-auto mt-1 max-w-[44ch] text-pretty text-muted-foreground">{text}</p>
        </div>
        {children && <div className="mt-3 flex flex-wrap justify-center gap-2">{children}</div>}
      </div>
    </div>
  );
}
