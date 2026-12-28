import { defaultRangeExtractor, type Range, useVirtualizer } from "@tanstack/react-virtual";
import {
  type FocusEvent, type KeyboardEvent, type ReactNode, useCallback, useLayoutEffect, useMemo, useRef, useState,
} from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { NameDialog } from "@/components/NameDialog";
import type { FeedInfo, ListId, TreeNode } from "../api";
import { nameOf, shorten, shortName } from "../feeds/name";
import { RenameFeed } from "../feeds/RenameFeed";
import type { Feeds } from "../feeds/useFeeds";
import type { OfferUndo } from "../home/useUndo";
import { useUnread } from "../home/useUnread";
import { useStableAll } from "../hooks/useStable";
import { pressedShortcut } from "../keyboard/shortcuts";
import { MoveTo } from "./MoveTo";
import { findNode, layOut, type Row, stepTo, targetsFor, withFeeds } from "./nodes";
import { type Question, type TreeActions, TreeRow } from "./TreeRow";
import type { Folders } from "./useTree";

/** Marks the element that the tree scrolls in: its own in the sidebar, the whole screen in Feeds. */
export const SCROLLER = "data-tree-scroller";

/** What every tree in the window shows and changes. */
export type TreeSource = {
  folders: Folders;
  feeds: Feeds;
  offerUndo: OfferUndo;
  onDoneAll: (list: ListId) => void;
  /** Shows the list of a folder or feed. */
  onOpen: (list: ListId, name: string) => void;
};

const listOf = (row: Row): ListId =>
  row.type === "folder" ? { type: "folder", id: row.id } : { type: "feed", id: row.feed.id };

/** Where the tree starts inside of what scrolls. What stands above it can change its height. */
function useOffset(tree: { current: HTMLElement | null }) {
  const [offset, setOffset] = useState(0);
  useLayoutEffect(() => {
    const scroller = tree.current!.closest(`[${SCROLLER}]`)!;
    const measure = () =>
      setOffset(Math.round(tree.current!.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(scroller.firstElementChild!);
    return () => observer.disconnect();
  }, [tree]);
  return offset;
}

/**
 * The folders and feeds. It is one stop for Tab, and the arrows move inside it. Only the rows that
 * can be seen are drawn. `details` adds a second line to each feed, and buttons that always show.
 */
export function Tree({ source, list = null, details, ...label }: {
  source: TreeSource;
  /** The list that is open. */
  list?: ListId | null;
  /** It must stay the same between renders. */
  details?: (feed: FeedInfo) => ReactNode;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  const { t } = useTranslation();
  const { folders, feeds: { feeds, change, remove, restore }, offerUndo, onDoneAll, onOpen } = source;
  const { tree: stored, closed, made } = folders;
  const unread = useUnread();
  const tree = useRef<HTMLDivElement>(null);

  const nodes = useMemo(() => withFeeds(stored ?? [], feeds ?? []), [stored, feeds]);
  const rows = useMemo(() => layOut(nodes, feeds ?? [], closed), [nodes, feeds, closed]);
  const hasFolders = nodes.some(({ type }) => type === "folder");

  /** The row that Tab stops at. When it goes away, the one that takes its place does. */
  const [stop, setStop] = useState<{ id: string; index: number } | null>(null);
  const [menu, setMenu] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Question | null>(null);

  const isOpenList = (row: Row) => {
    const own = listOf(row);
    return own.type === list?.type && own.id === list.id;
  };
  const listKey = list && `${list.type} ${list.id}`;
  /** What was last brought to the user's attention. */
  const [seen, setSeen] = useState<{ listKey: string | null; made: string | null }>({ listKey: null, made });
  const found = rows.findIndex(({ id }) => id === stop?.id);
  let current = found >= 0 ? found : Math.max(0, Math.min(stop?.index ?? 0, rows.length - 1));
  if (rows.length > 0 && (seen.listKey !== listKey || seen.made !== made)) {
    setSeen({ listKey, made });
    const isNew = seen.made !== made;
    const isStop = !isNew && isOpenList(rows[current]!);
    const next = isStop ? current : rows.findIndex((row) => (isNew ? row.id === made : isOpenList(row)));
    if (next >= 0) current = next;
  }
  const at = rows[current];
  if (at && (stop?.id !== at.id || stop.index !== current)) setStop({ id: at.id, index: current });

  // What they are about went away. They must not come back together with it.
  if (menu !== null && !rows.some(({ id }) => id === menu)) setMenu(null);
  if (dialog && !findNode(nodes, dialog.id)) setDialog(null);

  const offset = useOffset(tree);
  // eslint-disable-next-line react-hooks/incompatible-library -- nothing from it is memoised here
  const virtual = useVirtualizer<HTMLElement, HTMLElement>({
    count: rows.length,
    getScrollElement: () => tree.current?.closest<HTMLElement>(`[${SCROLLER}]`) ?? null,
    getItemKey: useCallback((index: number) => rows[index]!.id, [rows]),
    estimateSize: () => (details ? 54 : 28),
    overscan: 8,
    scrollMargin: offset,
    useFlushSync: false,
    // The stop for Tab is always there, also when it is far away.
    rangeExtractor: (range: Range) => {
      const drawn = defaultRangeExtractor(range);
      return drawn.includes(current) || current >= rows.length ? drawn : [...drawn, current].sort((a, b) => a - b);
    },
  });

  const stopRow = () => tree.current?.querySelector<HTMLElement>("[role=treeitem][tabindex='0']");
  /** The keys moved to another row, and it may not be drawn yet. */
  const wantsFocus = useRef(false);
  const hasFocus = useRef(false);
  const revealed = useRef<typeof seen>(seen);
  useLayoutEffect(() => {
    const row = stopRow();
    if (!row) return;
    // The row that had the focus is gone.
    const isLost = hasFocus.current && document.activeElement === document.body;
    const isNews = revealed.current !== seen && (seen.listKey !== null || seen.made !== revealed.current.made);
    revealed.current = seen;
    if (wantsFocus.current || isLost || (isNews && hasFocus.current)) row.focus({ preventScroll: true });
    if (wantsFocus.current || isLost || isNews) row.scrollIntoView({ block: "nearest" });
    wantsFocus.current = false;
  });

  const goTo = (index: number) => {
    const row = rows[index];
    if (!row) return;
    wantsFocus.current = true;
    setStop({ id: row.id, index });
  };

  const orSay = (stored: Promise<unknown>) => void stored.catch(() => toast.error(t("home.not_stored")));
  /** Says what went away, and offers to bring it back. */
  const offer = (text: string, removal: Promise<unknown>, bringBack: () => Promise<unknown>) =>
    void removal.catch(offerUndo(text, () => removal.then(bringBack)));

  const titleOf = (name: string) => name.trim() || t("folders.untitled");
  const open = (row: Row) => onOpen(listOf(row), row.type === "feed" ? nameOf(row.feed, t) : titleOf(row.name));
  const step = (id: string, by: 1 | -1) => {
    const next = stepTo(nodes, id, by);
    if (!next) return;
    wantsFocus.current = hasFocus.current;
    orSay(folders.move(id, next.parent, next.before));
  };
  const openMenu = (id: string, isOpen: boolean) => {
    setMenu(isOpen ? id : null);
    if (isOpen) setStop({ id, index: rows.findIndex((row) => row.id === id) });
  };

  const actions = useStableAll<TreeActions>({
    open,
    toggle: (id) => folders.setOpen(id, closed.has(id)),
    menu: openMenu,
    focus: () => stopRow()?.focus(),
    move: step,
    ask: setDialog,
    doneAll: onDoneAll,
    removePlace: (id) => orSay(folders.removePlace(id)),
    removeFolder: (id, name) =>
      offer(t("folders.removed", { name: shorten(titleOf(name)) }), folders.remove(id), () => folders.restore(id)),
    changeFeed: (id, values) => orSay(change(id, values)),
    removeFeed: (feed, places) =>
      offer(
        t(places > 1 ? "feeds.removed_everywhere" : "feeds.removed", { title: shortName(feed, t) }),
        remove(feed.id), () => restore(feed.id),
      ),
  });

  // Events in a menu come by here too, though it is drawn elsewhere.
  const isInside = (event: { currentTarget: Element; target: EventTarget }) => event.currentTarget.contains(event.target as Node);

  const onKeyDown = (event: KeyboardEvent) => {
    if (!at || event.defaultPrevented || !isInside(event)) return;
    const { key, altKey, ctrlKey, metaKey, shiftKey } = event;
    if (altKey && !ctrlKey && !metaKey && !shiftKey && (key === "ArrowUp" || key === "ArrowDown")) {
      event.preventDefault();
      step(at.id, key === "ArrowUp" ? -1 : 1);
      return;
    }
    const isFolder = at.type === "folder";
    const keys: Record<string, () => void> = {
      arrowdown: () => goTo(current + 1),
      arrowup: () => goTo(current - 1),
      home: () => goTo(0),
      end: () => goTo(rows.length - 1),
      arrowright: () => {
        if (isFolder && !at.isOpen) folders.setOpen(at.id, true);
        else if (rows[current + 1]?.parent === at.id) goTo(current + 1);
      },
      arrowleft: () => {
        if (isFolder && at.isOpen) folders.setOpen(at.id, false);
        else goTo(rows.findIndex(({ id }) => id === at.parent));
      },
      // Held since before the row had the focus, it does nothing.
      enter: () => !event.repeat && open(at),
      contextmenu: () => openMenu(at.id, true),
      "shift+f10": () => openMenu(at.id, true),
    };
    const shortcut = pressedShortcut(event) ?? "";
    // A button in the row that was clicked keeps this key.
    if (!Object.hasOwn(keys, shortcut) || (shortcut === "enter" && (event.target as Element).closest("button"))) return;
    event.preventDefault();
    keys[shortcut]!();
  };

  const onFocus = (event: FocusEvent) => {
    if (!isInside(event)) return;
    hasFocus.current = true;
    const index = Number((event.target as Element).closest<HTMLElement>("[role=treeitem]")?.dataset.index);
    if (rows[index]) setStop({ id: rows[index].id, index });
  };
  const onBlur = (event: FocusEvent) => {
    if (isInside(event)) hasFocus.current = tree.current!.contains(event.relatedTarget);
  };

  const count = (row: Row) => (row.type === "folder" ? unread?.folders[row.id] : unread?.feeds[row.feed.id]) ?? 0;

  return (
    <>
      <div
        ref={tree}
        role="tree"
        {...label}
        className="relative"
        style={{ height: virtual.getTotalSize() }}
        onKeyDown={onKeyDown}
        onFocus={onFocus}
        onBlur={onBlur}
      >
        {virtual.getVirtualItems().map(({ index, start }) => {
          const row = rows[index]!;
          return (
            <TreeRow
              key={row.id}
              row={row}
              index={index}
              top={start - offset}
              measure={virtual.measureElement}
              unread={count(row)}
              isCurrent={isOpenList(row)}
              isStop={index === current}
              isMenuOpen={menu === row.id}
              hasFolders={hasFolders}
              details={details}
              actions={actions}
            />
          );
        })}
      </div>
      {dialog && (
        <TreeDialog
          key={`${dialog.is} ${dialog.id}`}
          {...dialog}
          nodes={nodes}
          source={source}
          orSay={orSay}
          onClose={() => setDialog(null)}
          returnFocus={actions.focus}
        />
      )}
    </>
  );
}

/** What the menu of a row asks for: a name, or a place. */
function TreeDialog({ is, id, nodes, source: { folders, feeds: { feeds, change } }, orSay, ...dialog }: Question & {
  nodes: TreeNode[];
  source: TreeSource;
  /** Says when a change was not stored. */
  orSay: (stored: Promise<unknown>) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  const node = findNode(nodes, id);
  // It went away meanwhile.
  if (!node) return null;
  const feed = node.type === "feed" ? feeds!.find((other) => other.id === node.feedId)! : null;
  const name = node.type === "folder" ? node.name : "";
  if (is === "create") {
    return (
      <NameDialog
        title={t("folders.new")} initial="" save={t("folders.create")}
        onSave={(name) => orSay(folders.create(id, name))} {...dialog}
      />
    );
  }
  if (is === "move") {
    return (
      <MoveTo
        title={shorten(feed ? nameOf(feed, t) : name.trim() || t("folders.untitled"))}
        targets={targetsFor(nodes, id)} onMove={(folder) => orSay(folders.move(id, folder, null))} {...dialog}
      />
    );
  }
  if (feed) return <RenameFeed feed={feed} onRename={(name) => orSay(change(feed.id, { name }))} {...dialog} />;
  return (
    <NameDialog
      title={t("folders.rename")} initial={name} save={t("feeds.rename.save")}
      onSave={(next) => next !== name && orSay(folders.rename(id, next))} {...dialog}
    />
  );
}
