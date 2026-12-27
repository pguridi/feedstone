import { useVirtualizer } from "@tanstack/react-virtual";
import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { Card } from "../api";
import type { Commands } from "../commands/commands";
import { pressedShortcut, shortcutLabel } from "../keyboard/shortcuts";
import type { LayoutProps } from "../layouts/types";
import { ArticleRow } from "./ArticleRow";
import type { Empty, Section } from "./list";
import { Message } from "./Message";
import { screenNames } from "./screens";
import { useListPlace } from "./useListPlace";
import { LIST } from "./useSelection";

type Row = { key: string; height: number } & (
  | { kind: "heading" | "note" | "show_more" | "more" }
  | { kind: "card"; card: Card; position: number }
);
type Block = Section & { first: number; last: number };

const HEADING = 44;
/** Load the next page when this few rows are left below. */
const AHEAD = 30;

/** Puts all sections in one sequence of rows, so that one virtual list can draw them. */
function layOut(sections: Section[], canShowMore: boolean, hasNext: boolean) {
  const rows: Row[] = [];
  const blocks = sections.map((section): Block => {
    const { id, cards } = section;
    const first = rows.length;
    const isPriority = id === "priority";
    rows.push({ kind: "heading", key: `heading ${id}`, height: HEADING });
    if (isPriority && cards.length === 0) rows.push({ kind: "note", key: "note", height: 64 });
    cards.forEach((card, position) =>
      rows.push({ kind: "card", key: card.id, height: isPriority ? 62 : 53, card, position }),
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
  const { list, commands } = props;
  return (
    <>
      <h1 className="sr-only">{t(screenNames[list.view])}</h1>
      {list.status === "loading" && (
        <p role="status" className="p-5 text-muted-foreground">{t("home.loading")}</p>
      )}
      {list.status === "failed" && (
        <Message isAlert text={t("home.error")}>
          <Button size="sm" onClick={() => void list.reload()}>{t("home.try_again")}</Button>
        </Message>
      )}
      {list.empty && <EmptyList reason={list.empty} commands={commands} />}
      {list.sections.length > 0 && <Rows key={list.view} {...props} />}
    </>
  );
}

function EmptyList({ reason, commands }: { reason: Empty; commands: Commands }) {
  const { t } = useTranslation();
  return (
    <Message title={t(`home.empty.${reason}.title`)} text={t(`home.empty.${reason}.text`, { key: shortcutLabel(commands.save.keys[0]!) })}>
      {reason === "no_feeds" && (
        <Button size="sm" onClick={commands.feeds.run}>{t("home.add_feed")}</Button>
      )}
      {reason === "feeds_failing" && (
        <Button size="sm" onClick={commands.feeds.run}>{t("home.see_feeds")}</Button>
      )}
      {(reason === "offline" || reason === "feeds_failing" || reason === "no_articles") && (
        <Button size="sm" variant="outline" disabled={!commands.refresh.enabled} onClick={commands.refresh.run}>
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
  const { sections, canShowMore, hasNext, more, loadMore } = list;
  const { rows, blocks } = useMemo(
    () => layOut(sections, canShowMore, hasNext),
    [sections, canShowMore, hasNext],
  );
  const { selectedId } = selection;
  const current = rows.findIndex(({ key }) => key === selectedId);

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
    scrollPaddingStart: HEADING,
    scrollPaddingEnd: 8,
  });
  const items = virtual.getVirtualItems();
  const lastDrawn = items.at(-1)?.index ?? 0;

  useEffect(() => {
    // A list without everything else has no pages.
    if (rows.at(-1)?.kind !== "more" || !hasNext) return;
    if (more === "idle" && lastDrawn >= rows.length - AHEAD) void loadMore();
  }, [hasNext, more, loadMore, lastDrawn, rows]);

  const onScroll = useListPlace({ rows, current, selection, scroller, virtual, heading: HEADING });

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
      const page = scroller.current!.clientHeight - HEADING * 2;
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
    <div ref={scroller} {...{ [LIST]: "" }} onKeyDown={onKeyDown} onScroll={onScroll} className="h-full overflow-auto px-2 [overflow-anchor:none]">
      <div className="relative" style={{ height: virtual.getTotalSize() }}>
        {blocks.map(({ id, cards, first, last }) => {
          const top = virtual.measurementsCache[first]!.start;
          const place = (index: number, start: number) => ({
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
                className="sticky top-0 z-10 flex items-baseline gap-2 bg-background px-3 pt-3.5"
                style={{ height: HEADING }}
              >
                <h2 id={`section-${id}`} className="shrink-0 text-[15px] font-semibold whitespace-nowrap">{t(`home.sections.${id}`)}</h2>
                {id === "priority" && cards.length > 0 && (
                  <span className="truncate text-muted-foreground">{t("home.left", { count: cards.length })}</span>
                )}
                {id === "everything_else" && (
                  <span className="truncate text-muted-foreground">{t("home.newest_first")}</span>
                )}
              </div>
              <ul role="list">
                {drawn.map(({ index, start }) => {
                  const row = rows[index]!;
                  return row.kind === "card" && (
                    <li key={row.key} aria-setsize={cards.length} aria-posinset={row.position + 1} className="absolute inset-x-0" {...place(index, start)}>
                      <ArticleRow
                        card={row.card}
                        isPick={id === "priority"}
                        isCompact={compact}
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
                  <div key={key} className="absolute inset-x-0" {...place(index, start)}>
                    {kind === "note" && (
                      <div className="flex flex-col items-start gap-2 px-3 py-2 text-muted-foreground">
                        <p className="max-w-[60ch] text-pretty">{t(`home.${list.priorityNote}`)}</p>
                        {list.priorityNote === "no_important_feeds" && (
                          <Button size="sm" variant="outline" className="text-foreground" onClick={commands.feeds.run}>
                            {t("home.choose_feeds")}
                          </Button>
                        )}
                      </div>
                    )}
                    {kind === "show_more" && (
                      <Button size="sm" variant="ghost" className="text-muted-foreground" onClick={commands.show_more.run}>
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
