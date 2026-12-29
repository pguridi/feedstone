import { useId } from "react";

/** One of many things to choose, with a few words at the end of its line. */
export function Choice({ name, text, checked, disabled, onChange }: {
  name: string;
  text?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: () => void;
}) {
  const id = useId();
  return (
    <label className="flex min-w-0 items-baseline gap-2.5 rounded-[7px] px-3 py-2 hover:bg-foreground/4 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring has-disabled:text-muted-foreground has-disabled:hover:bg-transparent">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        aria-labelledby={id}
        aria-describedby={text && `${id}-text`}
        onChange={onChange}
        // Not behind a bar at the bottom when it gets the focus.
        className="size-3.5 shrink-0 translate-y-0.5 scroll-mt-4 scroll-mb-24 accent-primary outline-none"
      />
      {/* With large letters the words go below the name, so that it does not break. */}
      <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2.5">
        <span id={id} className="min-w-0 font-medium wrap-anywhere"><bdi>{name}</bdi></span>
        {text && <span id={`${id}-text`} className="ms-auto max-w-full shrink-0 text-end text-xs text-muted-foreground">{text}</span>}
      </span>
    </label>
  );
}
