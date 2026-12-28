import { cn } from "cn";
import { BookmarkIcon } from "lucide-react";
import { memo } from "react";
import { useTranslation } from "react-i18next";
import type { Card } from "../api";
import { articleName } from "./name";
import { timeAgo } from "./time";

/** One article in a list. */
export const ArticleRow = memo(function ArticleRow({ card, isPick, isCompact, isSelected, now, onOpen }: {
  card: Card;
  isPick: boolean;
  isCompact: boolean;
  isSelected: boolean;
  now: number;
  onOpen: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  return (
    <button
      type="button"
      aria-current={isSelected || undefined}
      // The list is one stop for Tab. J, K and the arrows move inside it.
      tabIndex={isSelected ? 0 : -1}
      onClick={() => onOpen(card.id)}
      className={cn(
        "grid w-full cursor-default grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3.5 gap-y-px rounded-[7px] px-3 text-start",
        // The colour of the selection already shows most of the focus.
        "focus-visible:outline-1 focus-visible:-outline-offset-1 focus-visible:outline-primary",
        isPick ? "py-[11px]" : "py-2",
        isSelected ? "bg-accent" : "hover:bg-foreground/4",
      )}
    >
      <span
        dir="auto"
        className={cn(
          "wrap-anywhere",
          isPick ? "line-clamp-3 font-semibold" : "truncate text-[13.5px] font-medium",
          isPick && (isCompact ? "text-sm" : "text-[15px]"),
          card.read && "font-normal text-muted-foreground",
        )}
      >
        {articleName(card.title, t)}
      </span>
      <span className="text-end text-xs whitespace-nowrap text-muted-foreground">
        {timeAgo(card.date, now, i18n.language)}
      </span>
      {/* The site decides the direction, so that it stays below a title in the same script. */}
      <span className="col-span-2 flex items-center gap-3">
        <span dir="auto" className="flex min-w-0 flex-1 gap-2.5 text-xs text-muted-foreground">
          <span className="truncate">{card.site}</span>
          {card.reason ? (
            <span className="shrink-0 text-primary">{t(`home.reasons.${card.reason.code}`)}</span>
          ) : (
            card.tags[0] && <span className="max-w-[40%] shrink-0 truncate">{card.tags[0]}</span>
          )}
        </span>
        {card.read && <span className="sr-only">{t("home.read")}</span>}
        {card.saved && (
          <>
            <BookmarkIcon aria-hidden className="size-3 shrink-0 fill-primary text-primary" />
            <span className="sr-only">{t("home.saved")}</span>
          </>
        )}
      </span>
    </button>
  );
});
