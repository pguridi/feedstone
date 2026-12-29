import { cn } from "cn";
import type { ComponentProps } from "react";

/** A field for text that is taken as it is typed, such as an address, a name or a search. */
export function Input({ className, ...props }: ComponentProps<"input">) {
  return (
    <input
      type="text"
      autoComplete="off"
      autoCapitalize="none"
      autoCorrect="off"
      spellCheck={false}
      className={cn(
        "h-9 w-full min-w-0 rounded-md border border-field bg-background px-3 placeholder:text-muted-foreground placeholder-shown:text-ellipsis read-only:text-muted-foreground aria-invalid:border-destructive",
        className,
      )}
      {...props}
    />
  );
}
