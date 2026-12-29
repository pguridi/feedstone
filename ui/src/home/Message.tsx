import type { ReactNode } from "react";

/** Says what happened when there is no list to show, and what to do about it. The title can be a name from outside. */
export function Message({ title, text, isAlert, isStatus, children }: {
  title?: string | null;
  text: string;
  isAlert?: boolean;
  isStatus?: boolean;
  children?: ReactNode;
}) {
  return (
    <div className="grid h-full place-content-center justify-items-center gap-1.5 p-8 text-center">
      <div role={isAlert ? "alert" : isStatus ? "status" : undefined}>
        {title && <p dir="auto" className="line-clamp-3 text-[0.9375rem] font-semibold wrap-anywhere">{title}</p>}
        <p className="mx-auto mt-1 max-w-[44ch] text-pretty text-muted-foreground">{text}</p>
      </div>
      {children && <div className="mt-3 flex gap-2">{children}</div>}
    </div>
  );
}
