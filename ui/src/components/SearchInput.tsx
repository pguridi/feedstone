import { cn } from "cn";
import { SearchIcon } from "lucide-react";
import type { ComponentProps, KeyboardEvent } from "react";
import { Input } from "@/components/ui/input";

/** A field to search in. `label` is read out and stands in it while it is empty. */
export function SearchInput({ label, className, onKeyDown, ...props }: { label: string } & ComponentProps<"input">) {
  return (
    <div className={cn("relative", className)}>
      <SearchIcon aria-hidden className="pointer-events-none absolute inset-y-0 start-2.5 my-auto size-4 text-muted-foreground" />
      <Input
        // Not of the type "search": Escape would empty it.
        role="searchbox"
        dir="auto"
        aria-label={label}
        placeholder={label}
        onKeyDown={(event: KeyboardEvent<HTMLInputElement>) => {
          // 229: in WebKit, the Enter that ends a composition comes after it.
          if (!event.nativeEvent.isComposing && event.keyCode !== 229) onKeyDown?.(event);
        }}
        className="ps-8.5"
        {...props}
      />
    </div>
  );
}
