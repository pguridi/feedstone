import { cn } from "cn";
import { StarIcon, TriangleAlertIcon, XIcon } from "lucide-react";
import type { MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { FeedInfo } from "../api";
import { toErrorCode } from "../api/errors";
import { domainOf } from "./address";
import { nameOf } from "./name";

/** One feed, with what can be done to it. */
export function FeedRow({ feed, unread, onImportant, onRemove }: {
  feed: FeedInfo;
  unread: number;
  onImportant: () => void;
  onRemove: (event: MouseEvent<HTMLButtonElement>) => void;
}) {
  const { t } = useTranslation();
  const { important, lastError } = feed;
  const title = nameOf(feed, t);
  const domain = domainOf(feed.site);
  const mark = t(important ? "feeds.unmark_important" : "feeds.mark_important", { title });
  const remove = t("feeds.remove_named", { title });
  return (
    <li className="flex items-start gap-1 rounded-[7px] py-2 ps-3 pe-1.5 hover:bg-foreground/4">
      <div className="min-w-0 flex-1">
        {/* The name decides the direction, so that the site stays below it. WebKit needs
            the alignment too. */}
        <div dir="auto" className="text-start">
          <p title={title} className="truncate text-[13.5px] font-medium">{title}</p>
          <p className="flex gap-2.5 text-xs text-muted-foreground">
            {domain && domain !== title && <bdi className="truncate">{domain}</bdi>}
            {unread > 0 && <bdi className="shrink-0">{t("feeds.unread", { count: unread })}</bdi>}
          </p>
        </div>
        {lastError && (
          <p className="mt-1 flex gap-1.5 text-xs text-pretty text-muted-foreground">
            <TriangleAlertIcon aria-hidden className="mt-0.5 size-3 shrink-0" />
            {t(`feeds.failing_errors.${toErrorCode(lastError)}`)}
          </p>
        )}
      </div>
      <Button
        variant="ghost" size="icon-sm" title={mark} aria-label={mark}
        className="text-muted-foreground" onClick={onImportant}
      >
        <StarIcon className={cn(important && "fill-primary text-primary")} />
      </Button>
      <Button
        variant="ghost" size="icon-sm" title={remove} aria-label={remove} data-remove
        className="text-muted-foreground" onClick={onRemove}
        // The focus moves to the next one, which a key that is still held would remove too.
        onKeyDown={(event) => {
          if (event.key === "Enter" && event.repeat) event.preventDefault();
        }}
      >
        <XIcon />
      </Button>
    </li>
  );
}
