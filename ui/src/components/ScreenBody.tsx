import type { ReactNode } from "react";
import { SCROLLER } from "../folders/Tree";

/** A screen that is one column with a title, such as Feeds. */
export function ScreenBody({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="min-w-0 flex-1 overflow-auto" {...{ [SCROLLER]: "" }}>
      <div className="mx-auto flex max-w-[680px] flex-col gap-8 px-8 pt-9 pb-24">
        <h1 className="text-lg font-semibold">{title}</h1>
        {children}
      </div>
    </div>
  );
}
