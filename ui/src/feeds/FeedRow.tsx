import { cn } from "cn";
import { StarIcon, XIcon } from "lucide-react";
import { memo, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { FeedInfo } from "../api";
import type { OfferUndo } from "../home/useUndo";
import { FeedDetails } from "./FeedDetails";
import { FeedMenu } from "./FeedMenu";
import { nameOf } from "./name";
import type { FeedChange } from "./useFeeds";

/** One feed, with what can be done to it. The functions must stay the same between renders. */
export const FeedRow = memo(function FeedRow({ feed, unread, onChange, onRemove, offerUndo }: {
  feed: FeedInfo;
  unread: number;
  onChange: (id: string, change: FeedChange) => void;
  onRemove: (event: MouseEvent<HTMLButtonElement>, feed: FeedInfo) => void;
  offerUndo: OfferUndo;
}) {
  const { t } = useTranslation();
  const { important } = feed;
  const title = nameOf(feed, t);
  const mark = t(important ? "feeds.unmark_important" : "feeds.mark_important", { title });
  const remove = t("feeds.remove_named", { title });
  return (
    <li className="flex items-start gap-1 rounded-[7px] py-2 ps-3 pe-1.5 hover:bg-foreground/4">
      {/* The name decides the direction, so that the details stay below it. WebKit needs the
          alignment too. */}
      <div dir="auto" className="min-w-0 flex-1 text-start">
        <p className="flex items-baseline gap-2.5">
          <span title={title} className="truncate text-[13.5px] font-medium">{title}</span>
          {unread > 0 && <bdi className="shrink-0 text-xs text-muted-foreground">{t("feeds.unread", { count: unread })}</bdi>}
        </p>
        <FeedDetails feed={feed} />
      </div>
      <Button
        variant="ghost" size="icon-sm" title={mark} aria-label={mark}
        className="text-muted-foreground" onClick={() => onChange(feed.id, { important: !important })}
      >
        <StarIcon className={cn(important && "fill-primary text-primary")} />
      </Button>
      <FeedMenu feed={feed} onChange={(change) => onChange(feed.id, change)} offerUndo={offerUndo} />
      <Button
        variant="ghost" size="icon-sm" title={remove} aria-label={remove} data-remove
        className="text-muted-foreground" onClick={(event) => onRemove(event, feed)}
        // The focus moves to the next one, which a key that is still held would remove too.
        onKeyDown={(event) => {
          if (event.key === "Enter" && event.repeat) event.preventDefault();
        }}
      >
        <XIcon />
      </Button>
    </li>
  );
});
