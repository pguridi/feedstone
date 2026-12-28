import { cn } from "cn";
import type { ReactNode, Ref } from "react";
import { SCROLLER } from "./scroller";

/**
 * A screen that is one column with a title, such as Feeds. A wide one has room for something beside
 * its list, and `100cqh` in it is the height of what is in view.
 */
export function ScreenBody({ title, text, isWide = false, scroller, onScroll, children }: {
  title: string;
  text?: string;
  isWide?: boolean;
  scroller?: Ref<HTMLDivElement>;
  onScroll?: () => void;
  children: ReactNode;
}) {
  return (
    <div
      ref={scroller}
      onScroll={onScroll}
      className={cn("min-w-0 flex-1 overflow-auto", isWide && "[container-type:size]")}
      {...{ [SCROLLER]: "" }}
    >
      <div className={cn("mx-auto flex flex-col px-8 pt-9 pb-24", isWide ? "max-w-[960px] gap-5" : "max-w-[680px] gap-8")}>
        <div>
          <h1 className="text-lg font-semibold">{title}</h1>
          {text && <p className="text-pretty text-muted-foreground">{text}</p>}
        </div>
        {children}
      </div>
    </div>
  );
}
