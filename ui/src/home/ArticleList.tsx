import { useVirtualizer } from "@tanstack/react-virtual";
import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { Card } from "../api";
import type { Commands } from "../commands/commands";
import { pressedShortcut, shortcutLabel } from "../keyboard/shortcuts";
import type { LayoutProps } from "../layouts/types";
import { ArticleRow, rowHeight } from "./ArticleRow";
import { SearchField } from "../search/SearchField";
import type { ListData, Section } from "./list";
import { Message } from "./Message";
import { toErrorCode } from "../api/errors";
import { screenNames } from "./screens";
import { CheckProgress } from "../feeds/CheckProgress";
import { useUnread } from "./useUnread";
import { useInView } from "./useInView";
import { useListPlace } from "./useListPlace";
import { LIST } from "./useSelection";

type Row = { key: string; height: number } & (
  | { kind: "heading" | "note" | "show_more" | "more" }
  | { kind: "card"; card: Card; position: number }
);
type Block = Section & { first: number; last: number };

/** How high a heading is before it is measured. With larger text it is higher. */
const HEADING = 44;
/** Load the next page when this few rows are left below. */
const AHEAD = 30;

/** Puts all sections in one sequence of rows, so that one virtual list can draw them. */
function layOut(sections: Section[], canShowMore: boolean, hasNext: boolean, isCompact: boolean) {
  const rows: Row[] = [];
  const blocks = sections.map((section): Block => {
    const { id, cards } = section;
    const first = rows.length;
    const isPriority = id === "priority";
    rows.push({ kind: "heading", key: `heading ${id}`, height: HEADING });
    if (isPriority && cards.length === 0) rows.push({ kind: "note", key: "note", height: 64 });
    cards.forEach((card, position) =>
      rows.push({ kind: "card", key: card.id, height: rowHeight(isPriority, isCompact), card, position }),
    );
    if (isPriority && canShowMore) rows.push({ kind: "show_more", key: "show_more", height: 40 });
    if (!isPriority && hasNext) rows.push({ kind: "more", key: "more", height: 44 });
    return { ...section, first, last: rows.length - 1 };
  });
  return { rows, blocks };
}

function useNow() {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

export function ArticleList(props: Pick<LayoutProps, "list" | "selection" | "commands"> & {
  /** For a narrow column. */
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const { list, selection, commands } = props;
  const { view, search } = list;
  const unread = useUnread();
  // Nothing to scroll yet. It ends when the list goes, or another search begins.
  useEffect(() => {
    if (search?.isStillSearching) void list.loadMore();
  });
  const content = (
    <>
      <h1 className="sr-only">{typeof view === "object" ? list.name : t(screenNames[view])}</h1>
      {list.status === "loading" && !search && (
        <p role="status" className="p-5 text-muted-foreground">{t("home.loading")}</p>
      )}
      {list.status === "failed" && (
        <Message isAlert text={t(search ? "search.failed" : "home.error")}>
          <Button size="sm" wraps onClick={() => void list.retry()}>{t("home.try_again")}</Button>
        </Message>
      )}
      {list.empty && <EmptyList list={list} reason={list.empty} commands={commands} />}
      {list.sections.length > 0 && <Rows key={list.key} {...props} />}
    </>
  );
  return (
    <div className="flex h-full flex-col">
      {search && <SearchField search={search} selection={selection} />}
      {list.checkTotal !== null && unread && (
        <CheckProgress unchecked={unread.unchecked} total={list.checkTotal} className="px-5 pt-3.5" />
      )}
      <div className="min-h-0 flex-1">{content}</div>
    </div>
  );
}

function EmptyList({ list, reason, commands }: {
  list: ListData;
  reason: NonNullable<ListData["empty"]>;
  commands: Commands;
}) {
  const { t } = useTranslation();
  if (reason === "nothing_here") return <Message title={list.name} text={t("home.nothing_here")} />;
  if (reason === "feed_failing" || reason === "folder_failing") {
    const text = reason === "folder_failing" ? "home.folder_failing" : `feeds.failing_errors.${toErrorCode(list.failure)}` as const;
    return (
      <Message title={list.name} text={t(text)}>
        <Button size="sm" wraps onClick={commands.feeds.run}>{t("home.see_feeds")}</Button>
      </Message>
    );
  }
  if (reason === "no_query") return <Message title={t("search.start.title")} text={t("search.start.text")} />;
  if (reason === "no_results") {
    return <Message isStatus title={t("search.none.title")} text={t("search.none.text")} />;
  }
  return (
    <Message title={t(`home.empty.${reason}.title`)} text={t(`home.empty.${reason}.text`, { key: shortcutLabel(commands.save.keys[0]!) })}>
      {reason === "feeds_failing" && (
        <Button size="sm" wraps onClick={commands.feeds.run}>{t("home.see_feeds")}</Button>
      )}
      {(reason === "offline" || reason === "feeds_failing" || reason === "no_articles") && (
        <Button size="sm" wraps variant="outline" disabled={!commands.refresh.enabled} onClick={commands.refresh.run}>
          {t("commands.names.refresh")}
        </Button>
      )}
    </Message>
  );
}

function Rows({ list, selection, commands, compact = false }: Parameters<typeof ArticleList>[0]) {
  const { t } = useTranslation();
  const now = useNow();
  const scroller = useRef<HTMLDivElement>(null);
  const { sections, canShowMore, hasNext, more, loadMore, look, hasPictures } = list;
  const { rows, blocks } = useMemo(
    () => layOut(sections, canShowMore, hasNext, compact),
    [sections, canShowMore, hasNext, compact],
  );
  const { selectedId } = selection;
  const current = rows.findIndex(({ key }) => key === selectedId);

  /** What the heading covers at the top, as it was measured. */
  const [heading, setHeading] = useState(HEADING);
  // eslint-disable-next-line react-hooks/incompatible-library -- nothing from it is memoised here
  const virtual = useVirtualizer<HTMLDivElement, HTMLElement>({
    count: rows.length,
    getScrollElement: () => scroller.current,
    getItemKey: useCallback((index: number) => rows[index]!.key, [rows]),
    estimateSize: (index) => rows[index]!.height,
    overscan: 8,
    // React 19 does not allow it in effects, where a command scrolls the list.
    useFlushSync: false,
    paddingEnd: 16,
    // Below the heading, which stays in view.
    scrollPaddingStart: heading,
    scrollPaddingEnd: 8,
  });
  const items = virtual.getVirtualItems();
  // All headings are as high as the first one.
  const measured = virtual.measurementsCache[0]!.size;
  if (measured !== heading) setHeading(measured);
  const lastDrawn = items.at(-1)?.index ?? 0;

  useEffect(() => {
    // A list without everything else has no pages.
    if (rows.at(-1)?.kind !== "more" || !hasNext) return;
    if (more === "idle" && lastDrawn >= rows.length - AHEAD) void loadMore();
  }, [hasNext, more, loadMore, lastDrawn, rows]);

  // Without the rows that are only drawn ahead.
  const { startIndex = 0, endIndex = -1 } = virtual.range ?? {};
  const inView = hasPictures ? rows.slice(startIndex, endIndex + 1) : [];
  useInView(inView.flatMap((row) => (row.kind === "card" ? [row.card] : [])), look);

  const place = useListPlace({ rows, current, selection, scroller, virtual, heading });

  const { open } = selection;
  const latestOpen = useRef(open);
  useEffect(() => {
    latestOpen.current = open;
  });
  const onOpen = useCallback((id: string) => latestOpen.current(id), []);

  const onKeyDown = (event: KeyboardEvent) => {
    const isOnRow = (event.target as Element).closest("li") !== null;
    if (isOnRow && event.key === " ") {
      // It scrolls, as in any page, where the button would open the article.
      event.preventDefault();
      const page = scroller.current!.clientHeight - heading * 2;
      virtual.scrollBy(event.shiftKey ? -page : page);
    }
    // Held since before the row had the focus.
    if (isOnRow && event.key === "Enter" && event.repeat) event.preventDefault();
    const command = { arrowdown: commands.next, arrowup: commands.previous }[pressedShortcut(event) ?? ""];
    if (!command) return;
    event.preventDefault();
    if (command.enabled) command.run();
  };

  return (
    <div ref={scroller} {...{ [LIST]: "" }} onKeyDown={onKeyDown} {...place} className="h-full overflow-auto px-2 [overflow-anchor:none]">
      <div className="@container relative" style={{ height: virtual.getTotalSize() }}>
        {blocks.map(({ id, cards, first, last }) => {
          const top = virtual.measurementsCache[first]!.start;
          const position = (index: number, start: number) => ({
            ref: virtual.measureElement,
            "data-index": index,
            style: { top: start - top },
          });
          const drawn = items.filter(({ index }) => index > first && index <= last);
          return (
            <section
              key={id}
              aria-labelledby={`section-${id}`}
              className="absolute inset-x-0"
              style={{ top, height: virtual.measurementsCache[last]!.end - top }}
            >
              <div
                ref={virtual.measureElement}
                data-index={first}
                className="sticky top-0 z-10 flex h-11 items-baseline gap-2 bg-background px-3 pt-3.5"
              >
                {id === "list" ? (
                  <h2 id={`section-${id}`} dir="auto" className="truncate text-[0.9375rem] font-semibold">{list.name}</h2>
                ) : (
                  <h2 id={`section-${id}`} className="shrink-0 text-[0.9375rem] font-semibold whitespace-nowrap">{t(`home.sections.${id}`)}</h2>
                )}
                {id === "priority" && cards.length > 0 && (
                  <span className="truncate text-muted-foreground">{t("home.left", { count: cards.length })}</span>
                )}
                {(id === "everything_else" || id === "results" || id === "list") && (
                  <span className="min-w-0 shrink-[99] truncate text-muted-foreground">{t("home.newest_first")}</span>
                )}
              </div>
              <ul role="list">
                {drawn.map(({ index, start }) => {
                  const row = rows[index]!;
                  return row.kind === "card" && (
                    <li key={row.key} aria-setsize={cards.length} aria-posinset={row.position + 1} className="absolute inset-x-0" {...position(index, start)}>
                      <ArticleRow
                        card={row.card}
                        isPick={id === "priority"}
                        isCompact={compact}
                        hasPictures={hasPictures}
                        isSelected={row.key === selectedId}
                        now={now}
                        onOpen={onOpen}
                      />
                    </li>
                  );
                })}
              </ul>
              {drawn.map(({ index, start }) => {
                const { kind, key } = rows[index]!;
                return kind !== "card" && (
                  <div key={key} className="absolute inset-x-0" {...position(index, start)}>
                    {kind === "note" && (
                      <div className="flex flex-col items-start gap-2 px-3 py-2 text-muted-foreground">
                        <p className="max-w-[60ch] text-pretty">{t(`home.${list.priorityNote}`)}</p>
                        {list.priorityNote === "no_important_feeds" && (
                          <div className="flex flex-wrap gap-2 text-foreground">
                            <Button size="sm" wraps variant="outline" onClick={commands.feeds.run}>{t("home.choose_feeds")}</Button>
                            <Button size="sm" wraps variant="outline" onClick={commands.topics.run}>{t("home.choose_topics")}</Button>
                          </div>
                        )}
                      </div>
                    )}
                    {kind === "show_more" && (
                      <Button size="sm" wraps variant="ghost" className="text-muted-foreground" onClick={commands.show_more.run}>
                        {t("home.show_more")}
                      </Button>
                    )}
                    {kind === "more" && (
                      <div className="flex h-11 items-center gap-3 px-3 text-muted-foreground">
                        {more === "failed" ? (
                          <>
                            <span role="alert">{t("home.more_failed")}</span>
                            <Button size="xs" variant="outline" onClick={() => void loadMore()}>
                              {t("home.try_again")}
                            </Button>
                          </>
                        ) : (
                          t("home.loading_more")
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </section>
          );
        })}
      </div>
    </div>
  );
}
