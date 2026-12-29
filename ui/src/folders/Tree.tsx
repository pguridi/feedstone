import { defaultRangeExtractor, type Range, useVirtualizer } from "@tanstack/react-virtual";
import {
  type FocusEvent, type KeyboardEvent, type ReactNode, useCallback, useLayoutEffect, useMemo, useRef, useState,
} from "react";
import { useTranslation } from "react-i18next";
import { NameDialog } from "@/components/NameDialog";
import { SCROLLER } from "@/components/scroller";
import type { FeedInfo, ListId, TreeNode } from "../api";
import { nameOf, shorten, shortName } from "../feeds/name";
import { RenameFeed } from "../feeds/RenameFeed";
import { TopicOf } from "../feeds/TopicOf";
import type { Feeds } from "../feeds/useFeeds";
import { keyOf } from "../home/useArticles";
import type { OfferUndo } from "../home/useUndo";
import { useUnread } from "../home/useUnread";
import { useStableAll } from "../hooks/useStable";
import { pressedShortcut } from "../keyboard/shortcuts";
import { MoveTo } from "./MoveTo";
import { NewFolder } from "./NewFolder";
import { findNode, folderTitle, hiding, isUnmade, layOut, placeOf, type Row, type Step, stepTo, targetsFor, withFeeds, withOnly } from "./nodes";
import { type Question, type TreeActions, TreeRow } from "./TreeRow";
import type { Folders } from "./useTree";

/** What every tree in the window shows and changes. */
export type TreeSource = {
  folders: Folders;
  feeds: Feeds;
  offerUndo: OfferUndo;
  /** Says when a change was not stored. */
  orSay: (stored: Promise<unknown>) => void;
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
 * can be seen are drawn. `details` adds a second line to each feed, and more buttons.
 */
export function Tree({ source, list = null, only, details, ...label }: {
  source: TreeSource;
  /** The list that is open. */
  list?: ListId | null;
  /** Leaves out all other feeds, and the folders without one of these. It must stay the same between renders. */
  only?: ReadonlySet<string>;
  /** It must stay the same between renders. */
  details?: (feed: FeedInfo) => ReactNode;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  const { t } = useTranslation();
  const { folders, feeds: { feeds, change, remove, restore }, offerUndo, orSay, onDoneAll, onOpen } = source;
  const { tree: stored, closed, made } = folders;
  const unread = useUnread();
  const tree = useRef<HTMLDivElement>(null);

  const whole = useMemo(() => withFeeds(stored ?? [], feeds ?? []), [stored, feeds]);
  const nodes = useMemo(() => (only ? withOnly(whole, only) : whole), [whole, only]);
  const rows = useMemo(() => layOut(nodes, feeds ?? [], closed), [nodes, feeds, closed]);
  const hasFolders = whole.some(({ type }) => type === "folder");

  /**
   * The row that Tab stops at. When a closed folder hides it, the folder is. When it goes away, the
   * one that takes its place is, until the one that was there `before` comes back.
   */
  const [stop, setStop] = useState<{ id: string; index: number; before?: string } | null>(null);
  const [menu, setMenu] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Question | null>(null);

  const listKey = list && keyOf(list);
  const isOpenList = (row: Row) => keyOf(listOf(row)) === listKey;
  /** The closed folders with the open list in them. */
  const holders = useMemo(
    () => new Set(listKey && hiding(nodes, closed, (node) =>
      keyOf({ type: node.type, id: node.type === "feed" ? node.feedId : node.id }) === listKey)),
    [nodes, closed, listKey],
  );
  /** What was last brought to the user's attention. */
  const [seen, setSeen] = useState<{ listKey: string | null; made: Folders["made"] }>({ listKey: null, made });
  const indexOf = (id: string | undefined) => (id === undefined ? -1 : rows.findIndex((row) => row.id === id));
  let current = indexOf(stop?.before);
  if (current < 0) current = indexOf(stop?.id);
  if (current < 0 && stop) current = indexOf(hiding(nodes, closed, ({ id }) => id === stop.id)[0]);
  const isGone = current < 0;
  if (isGone) current = Math.max(0, Math.min(stop?.index ?? 0, rows.length - 1));
  if (rows.length > 0 && (seen.listKey !== listKey || seen.made !== made)) {
    setSeen({ listKey, made });
    let next = -1;
    if (seen.made === made) {
      if (!isOpenList(rows[current]!)) next = rows.findIndex(isOpenList);
      // Who went on meanwhile stays where they are.
    } else if (stop?.id === made?.parent) next = indexOf(made?.id);
    if (next >= 0) current = next;
  }
  const at = rows[current];
  if (at && (stop?.id !== at.id || stop.index !== current)) {
    setStop({ id: at.id, index: current, before: isGone ? stop?.id : stop?.id === at.id ? stop.before : undefined });
  }

  // What they are about went away. They must not come back together with it.
  if (menu !== null && !rows.some(({ id }) => id === menu)) setMenu(null);
  const asked = dialog && findNode(nodes, dialog.id);
  if (dialog && !asked) setDialog(null);

  const offset = useOffset(tree);
  // eslint-disable-next-line react-hooks/incompatible-library -- nothing from it is memoised here
  const virtual = useVirtualizer<HTMLElement, HTMLElement>({
    count: rows.length,
    getScrollElement: () => tree.current?.closest<HTMLElement>(`[${SCROLLER}]`) ?? null,
    getItemKey: useCallback((index: number) => rows[index]!.id, [rows]),
    estimateSize: (index) => (!details ? 28 : rows[index]!.type === "folder" ? 36 : 54),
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
  const revealed = useRef(seen.listKey);
  useLayoutEffect(() => {
    const row = stopRow();
    if (!row) return;
    const active = document.activeElement;
    const focused = active?.closest("[role=treeitem]");
    // The row that had the focus is gone, or another one is the stop now.
    const isElsewhere = hasFocus.current && (active === document.body || (focused && focused !== row));
    const isNews = seen.listKey !== null && revealed.current !== seen.listKey;
    revealed.current = seen.listKey;
    const takesFocus = wantsFocus.current || isElsewhere;
    if (takesFocus) row.focus({ preventScroll: true });
    if (takesFocus || isNews) row.scrollIntoView({ block: "nearest" });
    wantsFocus.current = false;
  });

  const goTo = (index: number) => {
    const row = rows[index];
    if (!row) return;
    wantsFocus.current = true;
    setStop({ id: row.id, index });
  };

  /** Says what went away, and offers to bring it back. */
  const offer = (text: string, removal: Promise<unknown>, bringBack: () => Promise<unknown>) =>
    void removal.catch(offerUndo(text, () => removal.then(bringBack)));

  const open = (row: Row) => !isUnmade(row.id) && onOpen(listOf(row), row.type === "feed" ? nameOf(row.feed, t) : folderTitle(row.name, t));
  const step = (id: string, by: Step) => {
    const next = stepTo(nodes, id, by);
    if (!next) return;
    wantsFocus.current = hasFocus.current;
    orSay(folders.move(id, next.parent, next.before));
  };
  /** To another folder, which may be closed or far away. */
  const moveTo = (id: string, title: string, folder: string | null) => {
    const from = placeOf(whole, id);
    const target = folder === null ? null : findNode(whole, folder);
    if (!from || target?.type === "feed") return;
    offer(
      target ? t("folders.moved", { title: shorten(title), folder: shorten(folderTitle(target.name, t)) })
        : t("folders.moved_top", { title: shorten(title) }),
      folders.move(id, folder, null), () => folders.move(id, from.parent, from.before),
    );
  };
  const openMenu = (id: string, isOpen: boolean) => {
    setMenu(isOpen ? id : null);
    if (isOpen) setStop({ id, index: rows.findIndex((row) => row.id === id) });
  };

  const actions = useStableAll<TreeActions>({
    open,
    setAllOpen: folders.setAllOpen,
    toggle: (id) => folders.setOpen(id, closed.has(id)),
    menu: openMenu,
    focus: () => stopRow()?.focus(),
    move: step,
    ask: setDialog,
    doneAll: onDoneAll,
    removePlace: (id) => orSay(folders.removePlace(id)),
    removeFolder: (id, name) =>
      offer(t("folders.removed", { name: shorten(folderTitle(name, t)) }), folders.remove(id), () => folders.restore(id)),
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
    // Held since before the row had the focus, it does nothing.
    const openAt = () => !event.repeat && open(at);
    const menuAt = () => !isUnmade(at.id) && openMenu(at.id, true);
    const keys: Record<string, () => unknown> = {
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
      enter: openAt,
      " ": openAt,
      contextmenu: menuAt,
      "shift+f10": menuAt,
    };
    const shortcut = pressedShortcut(event) ?? "";
    // A button in the row that was clicked keeps these keys.
    if (!Object.hasOwn(keys, shortcut) || (keys[shortcut] === openAt && (event.target as Element).closest("button"))) return;
    event.preventDefault();
    keys[shortcut]!();
  };

  const onFocus = (event: FocusEvent) => {
    if (!isInside(event)) return;
    hasFocus.current = true;
    const index = Number((event.target as Element).closest<HTMLElement>("[role=treeitem]")?.dataset.index);
    // The keys chose it already.
    if (rows[index] && rows[index].id !== stop?.id) setStop({ id: rows[index].id, index });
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
              isHolder={holders.has(row.id)}
              isStop={index === current}
              isMenuOpen={menu === row.id}
              hasFolders={hasFolders} canCreate={!only}
              details={details}
              actions={actions}
            />
          );
        })}
      </div>
      {dialog && asked && (
        <TreeDialog
          key={`${dialog.is} ${dialog.id}`}
          is={dialog.is}
          node={asked}
          nodes={whole}
          source={source}
          onMove={moveTo}
          onClose={() => setDialog(null)}
          returnFocus={actions.focus}
        />
      )}
    </>
  );
}

/** What the menu of a row asks for: a name, a place, or a topic. */
function TreeDialog({ is, node, nodes, source, onMove, ...dialog }: {
  is: Question["is"];
  /** What it is about. */
  node: TreeNode;
  nodes: TreeNode[];
  source: TreeSource;
  onMove: (id: string, title: string, folder: string | null) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  const { folders, feeds: { feeds, change }, orSay } = source;
  const { id } = node;
  const feed = node.type === "feed" ? feeds!.find((other) => other.id === node.feedId)! : null;
  const name = node.type === "folder" ? node.name : "";
  if (is === "create") return <NewFolder source={source} parent={id} {...dialog} />;
  if (is === "move") {
    const title = feed ? nameOf(feed, t) : folderTitle(name, t);
    return <MoveTo title={shorten(title)} targets={targetsFor(nodes, id)} onMove={(folder) => onMove(id, title, folder)} {...dialog} />;
  }
  if (feed && is === "topic") return <TopicOf feed={feed} onChoose={(topic) => orSay(change(feed.id, { topic }))} {...dialog} />;
  if (feed) return <RenameFeed feed={feed} onRename={(name) => orSay(change(feed.id, { name }))} {...dialog} />;
  return (
    <NameDialog
      title={t("folders.rename")} initial={name} save={t("feeds.rename.save")}
      onSave={(next) => next !== name && orSay(folders.rename(id, next))} {...dialog}
    />
  );
}
