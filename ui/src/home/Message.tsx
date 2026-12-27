import type { ReactNode } from "react";

/** Says what happened when there is no list to show, and what to do about it. */
export function Message({ title, text, isAlert, children }: {
  title?: string;
  text: string;
  isAlert?: boolean;
  children?: ReactNode;
}) {
  return (
    <div className="grid h-full place-content-center justify-items-center gap-1.5 p-8 text-center">
      <div role={isAlert ? "alert" : undefined}>
        {title && <p className="text-[15px] font-semibold">{title}</p>}
        <p className="mt-1 max-w-[44ch] text-pretty text-muted-foreground">{text}</p>
      </div>
      {children && <div className="mt-3 flex gap-2">{children}</div>}
    </div>
  );
}
