import { type ReactNode, useId } from "react";
import { useTranslation } from "react-i18next";
import { RowMenu, type RowMenuProps } from "@/components/RowMenu";
import {
  DropdownMenuCheckboxItem, DropdownMenuItem, DropdownMenuPortal, DropdownMenuRadioGroup,
  DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "@/components/ui/dropdown-menu";
import type { FeedInfo, Interval, ListId } from "../api";
import { useSettings } from "../settings/context";
import { intervals } from "../settings/interval";
import { useTopicList } from "../topics/list";
import { choiceNames } from "./interval";
import { nameOf } from "./name";
import { topicLabel } from "./topic";
import type { FeedChange } from "./useFeeds";

const AS_APP = "as_app";

type Props = {
  feed: FeedInfo;
  onChange: (change: FeedChange) => void;
  onDoneAll: (list: ListId) => void;
  onRename: () => void;
  /** Asks for its topic. */
  onTopic: () => void;
  onRemove: () => void;
  /** What can be done with its place in the folders. */
  folderItems: ReactNode;
};

/** Apart from the menu, so that a list of closed ones does not make them. */
function Items({ feed, onChange, onDoneAll, onRename, onTopic, onRemove, folderItems }: Props) {
  const { t, i18n } = useTranslation();
  const { settings } = useSettings();
  const topics = useTopicList();
  const id = useId();
  const names = choiceNames(feed, settings?.interval, t, i18n.language);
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
                {names.asApp}
              </DropdownMenuRadioItem>
              {intervals.map((interval) => (
                <DropdownMenuRadioItem key={interval} value={interval}>
                  {interval === "automatic" ? names.automatic : t(`settings.interval.${interval}`)}
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
          </DropdownMenuSubContent>
        </DropdownMenuPortal>
      </DropdownMenuSub>
      <DropdownMenuItem
        inset disabled={topics.size === 0}
        aria-labelledby={`${id}-topic`}
        aria-describedby={feed.lostTopics ? `${id}-topic-text` : undefined}
        onSelect={onTopic}
      >
        <span className="min-w-0">
          <bdi id={`${id}-topic`} className="wrap-anywhere">{topicLabel(feed, topics, t)}</bdi>
          {feed.lostTopics && (
            <span id={`${id}-topic-text`} className="block text-xs text-pretty text-muted-foreground">{t("feeds.menu.lost_topic")}</span>
          )}
        </span>
      </DropdownMenuItem>
      <DropdownMenuCheckboxItem checked={feed.important} onCheckedChange={(important) => onChange({ important })}>
        {t("feeds.menu.important")}
      </DropdownMenuCheckboxItem>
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
      <DropdownMenuSeparator />
      <DropdownMenuItem inset onSelect={onRemove}>{t("feeds.menu.remove")}</DropdownMenuItem>
    </>
  );
}

/** What can be chosen for one feed. */
export function FeedMenu({ feed, onChange, onDoneAll, onRename, onTopic, onRemove, folderItems, ...menu }: Props & RowMenuProps) {
  const { t } = useTranslation();
  return (
    <RowMenu title={nameOf(feed, t)} width="w-72" {...menu}>
      <Items {...{ feed, onChange, onDoneAll, onRename, onTopic, onRemove, folderItems }} />
    </RowMenu>
  );
}
