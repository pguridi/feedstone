import { cn } from "cn";
import { useTranslation } from "react-i18next";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useIsWide } from "../hooks/useIsWide";
import { ALL } from "./place";

/** One list to choose. `count` is how many feeds it has, and is left out where that says nothing. */
export type TopicChoice = { id: string; name: string; count?: number; isBelow?: boolean };

/** The lists beside the feeds, or in a narrow window a select above them. */
export function TopicList({ choices, current, isSearching, onChoose }: {
  choices: TopicChoice[];
  current: string;
  /** The feeds are results. Any choice ends the search, also that of `current`. */
  isSearching: boolean;
  onChoose: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const isWide = useIsWide();
  const number = new Intl.NumberFormat(i18n.language);
  const inside = ({ name, count }: TopicChoice) => (
    <>
      <span className="min-w-0 break-words hyphens-auto">{name}</span>
      {/* Between the two when they are read out. */}
      {" "}
      {count !== undefined && <span className="ms-auto text-xs font-normal text-muted-foreground">{number.format(count)}</span>}
    </>
  );

  if (!isWide) {
    return (
      <Select value={isSearching ? "" : current} onValueChange={onChoose}>
        <SelectTrigger aria-label={t("discover.topics")} className="w-full max-w-72 data-[placeholder]:text-foreground">
          <SelectValue placeholder={t("discover.results")} />
        </SelectTrigger>
        <SelectContent position="popper" className="max-h-80">
          {choices.map((choice) => (
            <SelectItem key={choice.id} value={choice.id} className={cn(choice.isBelow && "ps-6")}>
              <span className="flex items-baseline gap-2">{inside(choice)}</span>
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    );
  }
  return (
    // It stays in view beside a long list, and scrolls by itself when it is taller than the window.
    <nav aria-label={t("discover.topics")} className="sticky top-6 -mx-0.5 max-h-[calc(100cqh-3rem)] self-start overflow-auto px-0.5">
      <ul>
        {choices.map((choice, index) => (
          <li
            key={choice.id}
            className={cn(choices[index - 1]?.id === ALL && "mt-2 border-t pt-2")}
          >
            <button
              type="button"
              aria-current={choice.id === current ? "true" : undefined}
              // After the first click the topics may have moved, and the second of two quick ones hits another.
              onClick={(event) => event.detail > 1 || onChoose(choice.id)}
              className={cn(
                "flex min-h-7 w-full cursor-default items-baseline gap-2 rounded-md px-2.5 py-1 text-start text-[0.8125rem]",
                choice.isBelow && "ps-6",
                choice.id === current ? "bg-foreground/9 font-semibold" : "hover:bg-foreground/4",
              )}
            >
              {inside(choice)}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
