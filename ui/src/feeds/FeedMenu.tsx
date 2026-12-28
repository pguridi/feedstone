import { EllipsisIcon } from "lucide-react";
import { type ReactNode, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal,
  DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuSub,
  DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type { FeedInfo, Interval, ListId } from "../api";
import { useSettings } from "../settings/context";
import { intervals } from "../settings/interval";
import { nameOf } from "./name";
import { RenameFeed } from "./RenameFeed";
import type { FeedChange } from "./useFeeds";

const AS_APP = "as_app";

type Props = {
  feed: FeedInfo;
  onChange: (change: FeedChange) => void;
  onDoneAll: (list: ListId) => void;
  /** What can be done with its place in the folders. */
  folderItems?: ReactNode;
};

/** Apart from the menu, so that a list of closed ones does not make them. */
function Items({ feed, onChange, onDoneAll, folderItems, onRename }: Props & { onRename: () => void }) {
  const { t, i18n } = useTranslation();
  const { settings } = useSettings();
  const id = useId();
  const ofApp = settings && t(`settings.interval.${settings.interval}`);
  return (
    <>
      <DropdownMenuItem inset onSelect={onRename}>{t("feeds.menu.rename")}</DropdownMenuItem>
      <DropdownMenuItem inset onSelect={() => onDoneAll({ type: "feed", id: feed.id })}>{t("commands.names.done_all")}</DropdownMenuItem>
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
              <DropdownMenuRadioItem value={AS_APP}>
                {ofApp
                  // It stands inside a sentence there.
                  ? t("feeds.menu.as_app_now", { every: ofApp.charAt(0).toLocaleLowerCase(i18n.language) + ofApp.slice(1) })
                  : t("feeds.menu.as_app")}
              </DropdownMenuRadioItem>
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
    </>
  );
}

/** What can be chosen for one feed. */
export function FeedMenu(props: Props) {
  const { feed, onChange } = props;
  const { t } = useTranslation();
  const trigger = useRef<HTMLButtonElement>(null);
  const [isRenaming, setRenaming] = useState(false);
  const name = t("feeds.menu.open", { title: nameOf(feed, t) });

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button ref={trigger} variant="ghost" size="icon-sm" title={name} aria-label={name} className="text-muted-foreground">
            <EllipsisIcon />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-72">
          <Items {...props} onRename={() => setRenaming(true)} />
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
