import { cn } from "cn";
import { ChevronRightIcon, StarIcon, TriangleAlertIcon, XIcon } from "lucide-react";
import { memo, type MouseEvent, type ReactNode, useId } from "react";
import { useTranslation } from "react-i18next";
import { SiteIcon } from "@/components/SiteIcon";
import { Button } from "@/components/ui/button";
import type { FeedInfo, ListId } from "../api";
import { FeedMenu } from "../feeds/FeedMenu";
import { nameOf } from "../feeds/name";
import type { FeedChange } from "../feeds/useFeeds";
import { isSame } from "../hooks/isSame";
import { FolderMenu, PlaceItems } from "./FolderMenu";
import { folderTitle, isUnmade, MAX_LEVEL, type Row, type Step } from "./nodes";

/** What the menu of a row asks for in a dialog. A new folder is made inside of `id`. */
export type Question = { is: "rename" | "create" | "move" | "topic"; id: string };

/** What the tree can do. It stays the same between renders, or every row would render each time. */
export type TreeActions = {
  open: (row: Row) => void;
  /** Opens a closed folder, and closes an open one. */
  toggle: (id: string) => void;
  setAllOpen: (isOpen: boolean) => void;
  /** Opens or closes the menu of a row. */
  menu: (id: string, isOpen: boolean) => void;
  /** Gives the focus to the row that has the stop for Tab. */
  focus: () => void;
  move: (id: string, by: Step) => void;
  ask: (question: Question) => void;
  doneAll: (list: ListId) => void;
  removePlace: (id: string) => void;
  removeFolder: (id: string, name: string) => void;
  changeFeed: (id: string, change: FeedChange) => void;
  /** `places` is in how many folders it stands. */
  removeFeed: (feed: FeedInfo, places: number) => void;
};

/** From this level on, the space before a row stops growing, so that its name stays readable. A number says how deep it is. */
const DEEP = 6;
const indent = (level: number) => (Math.min(level, DEEP) - 1) * 12;

/** The most that a number beside a name says. */
const MOST = 999;

/** Shows a button of a wide row only when somebody is there, or when nobody can hover. */
const QUIET = "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100";

/** It is no stop for Tab, because the tree is one. */
function RowButton({ name, isQuiet = true, onClick, children }: {
  name: string;
  isQuiet?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Button
      variant="ghost" size="icon-sm" tabIndex={-1} title={name} aria-label={name}
      className={cn("text-muted-foreground", isQuiet && QUIET)} onClick={onClick}
    >
      {children}
    </Button>
  );
}

/** One folder or feed. With `details` it is taller, and has more buttons. */
export const TreeRow = memo(function TreeRow({
  row, index, top, measure, unread, isCurrent, isHolder, isStop, isMenuOpen, hasFolders, canCreate, details, actions,
}: {
  row: Row;
  index: number;
  top: number;
  measure: (element: HTMLElement | null) => void;
  unread: number;
  /** Whether its list is open. */
  isCurrent: boolean;
  /** Whether it is closed and the open list is in it. */
  isHolder: boolean;
  /** Whether Tab stops here. The tree is one stop, so nothing else in it is. */
  isStop: boolean;
  isMenuOpen: boolean;
  /** Whether there is another place to move to. */
  hasFolders: boolean;
  /** Whether a new folder would show. */
  canCreate: boolean;
  details?: (feed: FeedInfo) => ReactNode;
  actions: TreeActions;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const { id, level } = row;
  const title = row.type === "feed" ? nameOf(row.feed, t) : folderTitle(row.name, t);
  const isWide = details !== undefined;
  const isMade = !isUnmade(id);
  const isEmpty = row.type === "folder" && isMade && row.isEmpty;
  /** Where there is no room for its details, a mark takes the place of the number. */
  const isStopped = !isWide && row.type === "feed" && row.feed.stopped !== null;
  const text = isEmpty ? t("folders.empty")
    : isStopped ? t("feeds.stopped.mark")
    : unread > 0 && t("feeds.unread", { count: unread });

  const onClick = (event: MouseEvent<HTMLElement>) => {
    // The menu is drawn elsewhere, but its clicks come by here too.
    const target = (event.target as Element).closest("[role=treeitem], button, [data-toggle]");
    if (target?.hasAttribute("data-toggle")) actions.toggle(id);
    else if (target === event.currentTarget) actions.open(row);
  };

  const place = {
    canMoveUp: row.canMoveUp,
    canMoveDown: row.canMoveDown,
    canMoveTo: hasFolders,
    onMove: (by: Step) => actions.move(id, by),
    onMoveTo: () => actions.ask({ is: "move", id }),
  };
  const menu = {
    open: isMenuOpen,
    onOpenChange: (isOpen: boolean) => actions.menu(id, isOpen),
    returnFocus: actions.focus,
    onRename: () => actions.ask({ is: "rename", id }),
    side: isWide ? ("left" as const) : ("right" as const),
    className: isWide
      ? `${QUIET} data-[state=open]:opacity-100`
      : "absolute inset-y-0 end-0 size-7 opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100 data-[state=open]:opacity-100",
  };

  return (
    <div
      ref={measure}
      role="treeitem"
      data-index={index}
      aria-level={level}
      aria-posinset={row.position + 1}
      aria-setsize={row.count}
      aria-expanded={row.type === "folder" ? row.isOpen : undefined}
      aria-current={isCurrent ? "page" : isHolder ? "true" : undefined}
      aria-disabled={isMade ? undefined : true}
      aria-labelledby={text ? `${uid}-name ${uid}-unread` : `${uid}-name`}
      aria-describedby={isWide && row.type === "feed" ? `${uid}-details` : undefined}
      tabIndex={isStop ? 0 : -1}
      onClick={onClick}
      style={{ top, paddingInlineStart: indent(level) + (isWide ? 12 : 8) }}
      className={cn(
        "group absolute inset-x-0 flex cursor-default",
        isWide ? "gap-1 rounded-[7px] pe-1.5" : "h-7 items-center rounded-md pe-2",
        // A folder has one line, beside a button that is taller.
        isWide && (row.type === "folder" ? "items-center py-0.5" : "items-start py-2"),
        isHolder && "font-semibold",
        (!isMade || (isStopped && !isCurrent)) && "text-muted-foreground",
        isCurrent ? "bg-foreground/9 font-semibold" : isWide ? "hover:bg-foreground/4" : "hover:bg-foreground/7",
      )}
    >
      {/* The arrow of a folder and the icon of a feed stand in one column. */}
      <span
        aria-hidden
        data-toggle={row.type === "folder" ? "" : undefined}
        className={cn(
          "grid min-w-4 shrink-0 place-items-center text-muted-foreground",
          !isWide ? "me-2.5 h-full" : row.type === "folder" ? "me-1 h-5" : "me-2 pt-0.5",
        )}
      >
        {row.type === "folder" ? (
          <ChevronRightIcon className={cn("size-3.5 transition-transform rtl:-scale-x-100", row.isOpen && "rotate-90")} />
        ) : (
          <SiteIcon file={row.feed.icon} name={title} size={isWide ? 32 : 16} />
        )}
      </span>
      {level >= DEEP && (
        <span
          aria-hidden data-level title={t("folders.level", { level })}
          className={cn("me-1.5 shrink-0 text-[0.625rem] font-normal text-muted-foreground tabular-nums", isWide && row.type === "feed" && "leading-5")}
        >
          {level}
        </span>
      )}
      {/* The name decides the direction, so that the details stay below it. WebKit needs the
          alignment too. */}
      <div
        dir="auto"
        className={cn(
          "min-w-0 flex-1 text-start",
          // Room for the button of the menu, where no number keeps it free.
          !isWide && !text && (isMenuOpen ? "pe-5" : "group-hover:pe-5 group-focus-visible:pe-5"),
        )}
      >
        <p className="flex items-baseline gap-2.5">
          <span id={`${uid}-name`} title={title} className={cn("truncate", isWide ? "text-[0.84375rem] font-medium" : "flex-1")}>{title}</span>
          {text && isWide && <bdi id={`${uid}-unread`} className="shrink-0 text-xs text-muted-foreground">{text}</bdi>}
        </p>
        {isWide && row.type === "feed" && <div id={`${uid}-details`}>{details(row.feed)}</div>}
      </div>
      {text && !isWide && (
        <span
          className={cn(
            "ms-2 shrink-0 text-xs font-normal tabular-nums group-hover:opacity-0 group-focus-visible:opacity-0",
            isCurrent ? "text-foreground/80" : "text-muted-foreground",
            isMenuOpen && "opacity-0",
          )}
        >
          {isStopped ? <TriangleAlertIcon aria-hidden className="size-3" />
            : !isEmpty && <span aria-hidden>{unread > MOST ? `${MOST}+` : unread}</span>}
          <span id={`${uid}-unread`} className={isEmpty && level < DEEP ? undefined : "sr-only"}>{text}</span>
        </span>
      )}
      {row.type === "folder" ? isMade && (
        <FolderMenu
          {...menu}
          title={title}
          place={place}
          isOpen={row.isOpen}
          onSetAllOpen={actions.setAllOpen}
          onDoneAll={() => actions.doneAll({ type: "folder", id })}
          onCreate={canCreate && level < MAX_LEVEL ? () => actions.ask({ is: "create", id }) : undefined}
          onRemove={() => actions.removeFolder(id, row.name)}
        />
      ) : (
        <>
          {isWide && (
            <RowButton
              name={t(row.feed.important ? "feeds.unmark_important" : "feeds.mark_important", { title })}
              isQuiet={!row.feed.important}
              onClick={() => actions.changeFeed(row.feed.id, { important: !row.feed.important })}
            >
              <StarIcon className={cn(row.feed.important && "fill-primary text-primary")} />
            </RowButton>
          )}
          <FeedMenu
            {...menu}
            feed={row.feed}
            onDoneAll={actions.doneAll}
            onChange={(change) => actions.changeFeed(row.feed.id, change)}
            onTopic={() => actions.ask({ is: "topic", id })}
            onRemove={() => actions.removeFeed(row.feed, row.places)}
            folderItems={
              <PlaceItems inset {...place} onRemovePlace={row.places > 1 ? () => actions.removePlace(id) : undefined} />
            }
          />
          {isWide && (
            <RowButton name={t("feeds.remove_named", { title })} onClick={() => actions.removeFeed(row.feed, row.places)}>
              <XIcon />
            </RowButton>
          )}
        </>
      )}
    </div>
  );
}, ({ row: before, ...old }, { row, ...next }) => isSame(old, next) && isSame(before, row));
