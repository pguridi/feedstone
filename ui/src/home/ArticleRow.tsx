import { cn } from "cn";
import { BookmarkIcon } from "lucide-react";
import { memo } from "react";
import { useTranslation } from "react-i18next";
import { SiteIcon } from "@/components/SiteIcon";
import { SmallPicture } from "@/components/SmallPicture";
import type { Card } from "../api";
import { articleName } from "./name";
import { timeAgo } from "./time";

const minHeight = { wide: 64, compact: 76 };

/**
 * About how high a row is, in pixels. Only a title in Priority can make it higher. All others have the
 * same height, with a picture or without.
 */
export const rowHeight = (isPick: boolean, isCompact: boolean) => (!isCompact ? minHeight.wide : isPick ? 94 : minHeight.compact);

/**
 * One article in a list. With `hasPictures`, each row keeps the room for one, so that a picture that
 * arrives later changes neither the lines of the title nor anything below it.
 */
export const ArticleRow = memo(function ArticleRow({ card, isPick, isCompact, hasPictures, isSelected, now, onOpen }: {
  card: Card;
  isPick: boolean;
  isCompact: boolean;
  hasPictures: boolean;
  isSelected: boolean;
  now: number;
  onOpen: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const time = <bdi className="text-xs whitespace-nowrap text-muted-foreground">{timeAgo(card.date, now, i18n.language)}</bdi>;
  const reason = card.reason && <span className={cn("shrink-0 text-primary", !isCompact && "ms-[3px]")}>{t(`home.reasons.${card.reason.code}`)}</span>;
  return (
    <button
      type="button"
      aria-current={isSelected || undefined}
      // The list is one stop for Tab. J, K and the arrows move inside it.
      tabIndex={isSelected ? 0 : -1}
      onClick={() => onOpen(card.id)}
      style={{ minHeight: isCompact ? minHeight.compact : minHeight.wide }}
      className={cn(
        "grid w-full cursor-default gap-x-3.5 rounded-[7px] px-3 py-2 text-start",
        // The colour of the selection already shows most of the focus.
        "focus-visible:outline-1 focus-visible:-outline-offset-1 focus-visible:outline-primary",
        isCompact ? "items-start" : "items-center",
        isCompact
          ? hasPictures && "grid-cols-[minmax(0,1fr)_72px]"
          : hasPictures ? "grid-cols-[minmax(0,1fr)_72px_minmax(4.25rem,auto)]" : "grid-cols-[minmax(0,1fr)_minmax(4.25rem,auto)]",
        isSelected ? "bg-accent" : "hover:bg-foreground/4",
      )}
    >
      <span className="min-w-0">
        <span
          dir="auto"
          className={cn(
            "wrap-anywhere",
            isPick ? "line-clamp-3 font-semibold" : "text-[13.5px] font-medium",
            !isPick && (isCompact ? "line-clamp-2" : "block truncate"),
            isPick && (isCompact ? "text-sm" : "text-[15px]"),
            card.read && "font-normal text-muted-foreground",
          )}
        >
          {articleName(card.title, t)}
        </span>
        {/* The site decides the direction, so that it stays below a title in the same script. */}
        <span dir="auto" className="mt-[3px] flex items-center gap-[7px] text-xs text-muted-foreground">
          <SiteIcon file={card.icon} name={card.site} size={16} />
          <span className="truncate">{card.site}</span>
          {!isCompact && (reason ?? (card.tags[0] && <span className="ms-[3px] max-w-[40%] shrink-0 truncate">{card.tags[0]}</span>))}
          {card.read && <span className="sr-only">{t("home.read")}</span>}
          {card.saved && (
            <>
              <BookmarkIcon aria-hidden className="size-3 shrink-0 fill-primary text-primary" />
              <span className="sr-only">{t("home.saved")}</span>
            </>
          )}
          {isCompact && <span className="ms-auto shrink-0">{time}</span>}
        </span>
        {isCompact && reason && <span className="mt-[3px] block truncate text-xs">{reason}</span>}
      </span>
      {hasPictures && (
        <SmallPicture
          file={card.thumbnail}
          data-thumbnail
          // Before `src`, or Safari loads it at once.
          loading="lazy"
          width={72}
          height={48}
          className={cn(
            "h-[48px] w-[72px] rounded-md bg-foreground/9 object-cover outline-1 -outline-offset-1 outline-foreground/12",
            card.read && "opacity-72",
          )}
        />
      )}
      {!isCompact && <span className="-col-end-1 text-end">{time}</span>}
    </button>
  );
});
