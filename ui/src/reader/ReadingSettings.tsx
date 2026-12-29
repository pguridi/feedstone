import { ALargeSmallIcon } from "lucide-react";
import { Popover } from "radix-ui";
import { cn } from "cn";
import { type CSSProperties, use, useId } from "react";
import { useTranslation } from "react-i18next";
import { SurfaceContext } from "@/components/surface";
import { Button } from "@/components/ui/button";
import { isMac } from "@/keyboard/platform";
import { fonts, palettes, type Reading } from "./appearance";

/** The limits are those of the contract. */
const sliders = [
  { key: "size", min: 14, max: 26, step: 1, unit: "pixels" },
  { key: "width", min: 48, max: 90, step: 1, unit: "characters" },
  { key: "spacing", min: 1.3, max: 2, step: 0.05, unit: "lines" },
] as const;

const keys = <T extends string>(record: Record<T, unknown>) => Object.keys(record) as T[];

type Props = { reading: Reading; onChange: (values: Partial<Reading>) => void; failed: boolean };

export function ReadingSettings({ reading, onChange, failed }: Props) {
  const { t, i18n } = useTranslation();
  const surface = use(SurfaceContext);
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label={t("reader.settings.title")}>
          <ALargeSmallIcon aria-hidden className="size-5" />
        </Button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          align="end"
          sideOffset={6}
          collisionPadding={12}
          aria-label={t("reader.settings.title")}
          style={surface.style}
          className={cn(surface.className, "z-50 grid max-h-(--radix-popover-content-available-height) w-72 max-w-(--radix-popover-content-available-width) gap-4 overflow-y-auto rounded-xl border bg-popover p-4 text-[0.8125rem] text-popover-foreground shadow-lg outline-none data-[state=open]:animate-in data-[state=open]:fade-in-0")}
        >
          {sliders.map(({ key, unit, ...range }) => {
            const value = number.format(reading[key]);
            return (
              <label key={key} className="grid grid-cols-[1fr_auto] gap-y-1">
                <span>{t(`reader.settings.${key}`)}</span>
                <span aria-hidden className="text-muted-foreground tabular-nums">{value}</span>
                <input
                  type="range"
                  {...range}
                  value={reading[key]}
                  aria-label={t(`reader.settings.${key}`)}
                  aria-valuetext={t(`reader.settings.${unit}`, { value })}
                  onChange={(event) => onChange({ [key]: event.target.valueAsNumber })}
                  className="col-span-2 w-full accent-primary"
                />
              </label>
            );
          })}
          <Choice
            title={t("reader.settings.font")}
            options={keys(fonts)}
            chosen={reading.font}
            onChoose={(font) => onChange({ font })}
            nameOf={(font) => t(isMac() ? `reader.settings.mac.${font}` : `reader.settings.${font}`)}
            styleOf={(font) => ({ fontFamily: fonts[font] })}
          />
          <Choice
            title={t("reader.settings.background")}
            options={["auto", ...keys(palettes)]}
            chosen={reading.background}
            onChoose={(background) => onChange({ background })}
            nameOf={(background) => t(`reader.settings.${background}`)}
            styleOf={(background) =>
              background === "auto"
                ? {}
                : { background: palettes[background]["--background"], color: palettes[background]["--foreground"] }
            }
          />
          {failed && <p role="alert" className="text-destructive">{t("reader.settings.failed")}</p>}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

type ChoiceProps<T extends string> = {
  title: string;
  options: T[];
  chosen: T;
  onChoose: (option: T) => void;
  nameOf: (option: T) => string;
  styleOf: (option: T) => CSSProperties;
};

/** Radio buttons that look like what they choose. */
function Choice<T extends string>({ title, options, chosen, onChoose, nameOf, styleOf }: ChoiceProps<T>) {
  const name = useId();
  return (
    <fieldset>
      <legend className="mb-1.5">{title}</legend>
      <div className="grid grid-cols-2 gap-1.5">
        {options.map((option) => (
          <label
            key={option}
            style={styleOf(option)}
            className="flex min-h-9 cursor-pointer items-center justify-center rounded-md border px-2 py-1 text-center leading-tight has-checked:border-primary has-checked:ring-1 has-checked:ring-primary has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-ring"
          >
            <input
              type="radio"
              name={name}
              checked={option === chosen}
              onChange={() => onChoose(option)}
              className="sr-only"
            />
            {nameOf(option)}
          </label>
        ))}
      </div>
    </fieldset>
  );
}
