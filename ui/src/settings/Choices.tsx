import { cn } from "cn";
import { type ReactNode, useId } from "react";

type Choice<Value> = { value: Value; name: string; text?: string; drawing?: ReactNode };

/** One setting with all its choices in view. */
export function Choices<Value extends string>({ title, text, value, choices, onChange }: {
  title: string;
  text: string;
  value: Value;
  choices: Choice<Value>[];
  onChange: (value: Value) => void;
}) {
  const id = useId();
  const hasDrawings = choices.some(({ drawing }) => drawing);
  return (
    <fieldset aria-describedby={`${id}-text`}>
      <legend className="text-[0.9375rem] font-semibold">{title}</legend>
      <p id={`${id}-text`} className="mt-1 text-pretty text-muted-foreground">{text}</p>
      <div className={cn("mt-3 grid", hasDrawings ? "grid-cols-2 gap-3" : "-mx-3")}>
        {choices.map((choice) => (
          <label
            key={choice.value}
            className={cn(
              "grid grid-cols-[auto_minmax(0,1fr)] content-start gap-x-2.5 rounded-[7px] px-3 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring",
              hasDrawings ? "border py-3 has-checked:border-primary has-checked:bg-accent/50" : "py-2 hover:bg-foreground/4",
            )}
          >
            {choice.drawing && (
              <span className="col-span-2 mb-3 flex justify-center rounded-md bg-muted px-3 py-4">{choice.drawing}</span>
            )}
            <input
              type="radio"
              name={id}
              checked={choice.value === value}
              aria-labelledby={`${id}-${choice.value}`}
              aria-describedby={choice.text && `${id}-${choice.value}-text`}
              onChange={() => onChange(choice.value)}
              className="mt-[3px] size-3.5 accent-primary outline-none"
            />
            <span>
              <span id={`${id}-${choice.value}`} className="font-medium">{choice.name}</span>
              {choice.text && (
                <span id={`${id}-${choice.value}-text`} className="block text-pretty text-muted-foreground">{choice.text}</span>
              )}
            </span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}
