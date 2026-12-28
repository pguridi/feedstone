import { useId } from "react";

/** One thing to turn on or off, with a sentence on what it does. */
export function CheckRow({ name, text, checked, onChange }: {
  name: string;
  text: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <label className="-mx-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-2.5 rounded-[7px] px-3 py-2 hover:bg-foreground/4 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring">
      <input
        type="checkbox"
        checked={checked}
        aria-labelledby={`${id}-name`}
        aria-describedby={`${id}-text`}
        onChange={(event) => onChange(event.target.checked)}
        className="mt-[3px] size-3.5 accent-primary outline-none"
      />
      <span>
        <span id={`${id}-name`} className="font-medium">{name}</span>
        <span id={`${id}-text`} className="block text-pretty text-muted-foreground">{text}</span>
      </span>
    </label>
  );
}
