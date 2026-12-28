import { cn } from "cn";
import { ChevronRightIcon, StarIcon, XIcon } from "lucide-react";
import { memo, type MouseEvent, type ReactNode, useId } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { FeedInfo, ListId } from "../api";
import { FeedMenu } from "../feeds/FeedMenu";
import { nameOf } from "../feeds/name";
import type { FeedChange } from "../feeds/useFeeds";
import { isSame } from "../hooks/isSame";
import { FolderMenu, PlaceItems } from "./FolderMenu";
import { folderTitle, MAX_LEVEL, type Row } from "./nodes";

/** What the menu of a row asks for in a dialog. A new folder is made inside of `id`. */
export type Question = { is: "rename" | "create" | "move"; id: string };

/** What the tree can do. It stays the same between renders, or every row would render each time. */
export type TreeActions = {
  open: (row: Row) => void;
  /** Opens a closed folder, and closes an open one. */
  toggle: (id: string) => void;
  /** Opens or closes the menu of a row. */
  menu: (id: string, isOpen: boolean) => void;
  /** Gives the focus to the row that has the stop for Tab. */
  focus: () => void;
  move: (id: string, by: 1 | -1) => void;
  ask: (question: Question) => void;
  doneAll: (list: ListId) => void;
  removePlace: (id: string) => void;
  removeFolder: (id: string, name: string) => void;
  changeFeed: (id: string, change: FeedChange) => void;
  /** `places` is in how many folders it stands. */
  removeFeed: (feed: FeedInfo, places: number) => void;
};

/** The space before a level. A deep one gets no more than the sixth, so that its name stays readable. */
const indent = (level: number) => (Math.min(level, 6) - 1) * 12;

/** The most that a number beside a name says. */
const MOST = 999;

/** It is no stop for Tab, because the tree is one. */
function RowButton({ name, onClick, children }: { name: string; onClick: () => void; children: ReactNode }) {
  return (
    <Button
      variant="ghost" size="icon-sm" tabIndex={-1} title={name} aria-label={name}
      className="text-muted-foreground" onClick={onClick}
    >
      {children}
    </Button>
  );
}

/** One folder or feed. With `details` it is taller, and has buttons that always show. */
export const TreeRow = memo(function TreeRow({
  row, index, top, measure, unread, isCurrent, isStop, isMenuOpen, hasFolders, details, actions,
}: {
  row: Row;
  index: number;
  top: number;
  measure: (element: HTMLElement | null) => void;
  unread: number;
  /** Whether its list is open. */
  isCurrent: boolean;
  /** Whether Tab stops here. The tree is one stop, so nothing else in it is. */
  isStop: boolean;
  isMenuOpen: boolean;
  /** Without folders, no row needs room for their arrows. */
  hasFolders: boolean;
  details?: (feed: FeedInfo) => ReactNode;
  actions: TreeActions;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const { id, level } = row;
  const title = row.type === "feed" ? nameOf(row.feed, t) : folderTitle(row.name, t);
  const isWide = details !== undefined;
  const text = unread > 0 && t("feeds.unread", { count: unread });

  const onClick = (event: MouseEvent<HTMLElement>) => {
    // The menu is drawn elsewhere, but its clicks come by here too.
    const target = (event.target as Element).closest("[role=treeitem], button, [data-toggle]");
    if (target?.hasAttribute("data-toggle")) actions.toggle(id);
    else if (target === event.currentTarget) actions.open(row);
  };

  const place = {
    canMoveUp: row.position > 0,
    canMoveDown: row.position < row.count - 1,
    canMoveTo: hasFolders,
    onMove: (by: 1 | -1) => actions.move(id, by),
    onMoveTo: () => actions.ask({ is: "move", id }),
  };
  const menu = {
    open: isMenuOpen,
    onOpenChange: (isOpen: boolean) => actions.menu(id, isOpen),
    returnFocus: actions.focus,
    onRename: () => actions.ask({ is: "rename", id }),
    className: isWide
      ? undefined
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
      aria-current={isCurrent ? "page" : undefined}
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
        isCurrent ? "bg-foreground/9 font-semibold" : isWide ? "hover:bg-foreground/4" : "hover:bg-foreground/7",
      )}
    >
      {(hasFolders || !isWide) && (
        <span
          aria-hidden
          data-toggle={row.type === "folder" ? "" : undefined}
          className={cn("grid w-4 shrink-0 place-items-center text-muted-foreground", isWide ? "me-1 h-5" : "me-2.5 h-full")}
        >
          {row.type === "folder" && (
            <ChevronRightIcon className={cn("size-3.5 transition-transform rtl:-scale-x-100", row.isOpen && "rotate-90")} />
          )}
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
          <span id={`${uid}-name`} title={title} className={cn("truncate", isWide ? "text-[13.5px] font-medium" : "flex-1")}>{title}</span>
          {text && isWide && <bdi id={`${uid}-unread`} className="shrink-0 text-xs text-muted-foreground">{text}</bdi>}
        </p>
        {isWide && row.type === "feed" && <div id={`${uid}-details`}>{details(row.feed)}</div>}
      </div>
      {text && !isWide && (
        <span
          className={cn(
            "ms-2 shrink-0 text-xs font-normal text-muted-foreground tabular-nums group-hover:opacity-0 group-focus-visible:opacity-0",
            isMenuOpen && "opacity-0",
          )}
        >
          <span aria-hidden>{unread > MOST ? `${MOST}+` : unread}</span>
          <span id={`${uid}-unread`} className="sr-only">{text}</span>
        </span>
      )}
      {row.type === "folder" ? (
        <FolderMenu
          {...menu}
          title={title}
          place={place}
          onDoneAll={() => actions.doneAll({ type: "folder", id })}
          onCreate={level < MAX_LEVEL ? () => actions.ask({ is: "create", id }) : undefined}
          onRemove={() => actions.removeFolder(id, row.name)}
        />
      ) : (
        <>
          {isWide && (
            <RowButton
              name={t(row.feed.important ? "feeds.unmark_important" : "feeds.mark_important", { title })}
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
