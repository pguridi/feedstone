import { EllipsisIcon } from "lucide-react";
import { type ReactNode, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal,
  DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuSub,
  DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type { FeedInfo, Interval } from "../api";
import { useApi } from "../api/context";
import type { OfferUndo } from "../home/useUndo";
import { intervals } from "./interval";
import { nameOf } from "./name";
import { RenameFeed } from "./RenameFeed";
import type { FeedChange } from "./useFeeds";

const AS_APP = "as_app";

/** What can be chosen for one feed. */
export function FeedMenu({ feed, onChange, offerUndo, folderItems }: {
  feed: FeedInfo;
  onChange: (change: FeedChange) => void;
  offerUndo: OfferUndo;
  /** What can be done with its place in the folders. */
  folderItems?: ReactNode;
}) {
  const { t } = useTranslation();
  const api = useApi();
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [isRenaming, setRenaming] = useState(false);
  const name = t("feeds.menu.open", { title: nameOf(feed, t) });

  async function markAllDone() {
    try {
      const { at, count } = await api.doneAll({ type: "feed", id: feed.id });
      if (count === 0) toast(t("feeds.done_all_none"));
      else offerUndo(t("feeds.done_all", { count }), () => api.undoDoneAll(at));
    } catch {
      toast.error(t("home.not_stored"));
    }
  }

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button ref={trigger} variant="ghost" size="icon-sm" title={name} aria-label={name} className="text-muted-foreground">
            <EllipsisIcon />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-72">
          <DropdownMenuItem inset onSelect={() => setRenaming(true)}>{t("feeds.menu.rename")}</DropdownMenuItem>
          <DropdownMenuItem inset onSelect={() => void markAllDone()}>{t("feeds.menu.done_all")}</DropdownMenuItem>
          {folderItems}
          <DropdownMenuSeparator />
          <DropdownMenuSub>
            <DropdownMenuSubTrigger inset>{t("feeds.menu.interval")}</DropdownMenuSubTrigger>
            <DropdownMenuPortal>
              <DropdownMenuSubContent>
                <DropdownMenuRadioGroup
                  value={feed.interval ?? AS_APP}
                  onValueChange={(value) => onChange({ interval: value === AS_APP ? null : (value as Interval) })}
                >
                  <DropdownMenuRadioItem value={AS_APP}>{t("feeds.menu.as_app")}</DropdownMenuRadioItem>
                  {intervals.map((interval) => (
                    <DropdownMenuRadioItem key={interval} value={interval}>
                      {t(`settings.interval.${interval}`)}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuSubContent>
            </DropdownMenuPortal>
          </DropdownMenuSub>
          {feed.canLoadPages && (
            <DropdownMenuCheckboxItem checked={feed.fullPage} onCheckedChange={(fullPage) => onChange({ fullPage })}>
              {t("feeds.menu.full_page")}
            </DropdownMenuCheckboxItem>
          )}
          <DropdownMenuCheckboxItem
            checked={feed.private}
            aria-labelledby={`${id}-private`}
            aria-describedby={`${id}-private-text`}
            onCheckedChange={(isPrivate) => onChange({ private: isPrivate })}
          >
            <span>
              <span id={`${id}-private`}>{t("feeds.menu.private")}</span>
              <span id={`${id}-private-text`} className="block text-xs text-pretty text-muted-foreground">
                {t("feeds.menu.private_text")}
              </span>
            </span>
          </DropdownMenuCheckboxItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {isRenaming && (
        <RenameFeed
          feed={feed}
          onRename={(next) => onChange({ name: next })}
          onClose={() => setRenaming(false)}
          returnFocus={trigger}
        />
      )}
    </>
  );
}
