import { cn } from "cn";
import { type KeyboardEvent, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import { SearchInput } from "@/components/SearchInput";
import { Button } from "@/components/ui/button";
import type { CatalogueFeed, ReadingLanguage, Suggestion } from "../api";
import type { Commands } from "../commands/commands";
import { shorten, shortName } from "../feeds/name";
import type { TreeSource } from "../folders/Tree";
import { useStableAll } from "../hooks/useStable";
import { type Language, languageIds } from "../i18n";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";
import { useReadingLanguages } from "../settings/useReadingLanguages";
import { FeedRow, type RowActions } from "./FeedRow";
import { type Entry, find, indexCatalogue, inLanguages, inTopic } from "./filter";
import { ALL, FOR_YOU, PAGE, type Place, type View } from "./place";
import { type TopicChoice, TopicList } from "./TopicList";
import { useCatalogue } from "./useCatalogue";

const none: Entry[] = [];

/** The feeds that come with the app, by topic. Only "Latest articles" and following ask a site. */
export function DiscoverScreen({ place, startLanguages, tree, commands, onStored }: {
  place: Place;
  /** The languages that were chosen at the first start and are not stored yet. */
  startLanguages: ReadingLanguage[] | null;
  tree: TreeSource;
  commands: Commands;
  /** Feeds were followed or removed. */
  onStored: () => void;
}) {
  const { t, i18n } = useTranslation();
  const { catalogue, failed, load, follow, unfollow, restore } = useCatalogue(onStored);
  const [view, setView] = useState(place.view);
  useEffect(() => place.keepView(view), [place, view]);
  /** For this visit only. */
  const { languages, toggle } = useReadingLanguages(useState(startLanguages?.length ? startLanguages : null));
  /** Those of when the list was opened, so that one that is followed stays in its place. */
  const [suggestions, setSuggestions] = useState<Suggestion[] | null>(null);
  if (catalogue && !suggestions) setSuggestions(catalogue.suggestions);

  const entries = useMemo(() => (catalogue ? indexCatalogue(catalogue, t("discover.podcast")) : none), [catalogue, t]);
  const readable = inLanguages(entries, languages);
  const isSearching = view.search.trim() !== "";
  const chosen = view.topic ?? FOR_YOU;
  const topic = isSearching || (chosen === FOR_YOU && !suggestions?.length) ? ALL : chosen;
  const isForYou = topic === FOR_YOU;

  const listOf = (all: Entry[]): Entry[] => {
    if (isSearching) return find(all, view.search);
    if (isForYou) return suggestions!.flatMap(({ id }) => all.find(({ feed }) => feed.id === id) ?? []);
    return topic === ALL ? all : inTopic(all, topic);
  };
  const found = listOf(readable);
  const hasMoreElsewhere = (isSearching || found.length === 0) && listOf(entries).length > found.length;

  /** The icons that were loaded for followed feeds. They arrive while the screen is open. */
  const loaded = useMemo(() => new Map(tree.feeds.feeds?.map(({ id, icon }) => [id, icon])), [tree.feeds.feeds]);

  const topics = catalogue?.topics ?? [];
  const nameOf = (id: string) => topics.find((one) => one.id === id)?.name[i18n.language as Language] ?? id;
  /** The topic on the first level whose second level is shown. */
  const opened = topics.find(({ id }) => id === topic)?.parent ?? topic;
  const choices: TopicChoice[] = [
    ...(isForYou || catalogue?.suggestions.length ? [{ id: FOR_YOU, name: t("discover.for_you") }] : []),
    { id: ALL, name: t("discover.all"), count: readable.length },
    ...topics
      .filter(({ parent }) => parent === null || parent === opened)
      .map(({ id, parent }) => ({ id, name: nameOf(id), count: inTopic(readable, id).length, isBelow: parent !== null })),
  ];

  const because = (id: string): string | undefined => {
    const feeds = suggestions?.find((one) => one.id === id)?.because
      .flatMap((one) => tree.feeds.feeds?.find((feed) => feed.id === one) ?? []);
    const [first, second] = feeds?.map((feed) => {
      // Until it was read for the first time it is called by its host.
      const isUnread = !feed.named && feed.title === feed.host;
      const known = isUnread && catalogue?.feeds.find(({ followed }) => followed === feed.id);
      return known ? shorten(known.title) : shortName(feed, t);
    }) ?? [];
    if (!first) return undefined;
    return second ? t("discover.because_both", { first, second }) : t("discover.because", { first });
  };

  const scroller = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const isThere = catalogue !== null;
  useLayoutEffect(() => {
    if (isThere) scroller.current!.scrollTop = place.top();
  }, [isThere, place]);

  /** The row that has the focus. */
  const focused = useRef<{ row: Element; index: number } | null>(null);
  // A feed that stopped is left out once it is unfollowed.
  useLayoutEffect(() => {
    const old = focused.current;
    if (!old || old.row.isConnected || document.activeElement !== document.body) return;
    focused.current = null;
    const next = list.current?.children[old.index] ?? list.current;
    (next as HTMLElement | null)?.focus({ preventScroll: true });
  });

  /** Another list begins at its top, without moving the topics beside it. */
  const show = (next: Partial<View>) => {
    setView({ ...view, ...next, count: PAGE });
    const top = Math.max(0, (body.current?.offsetTop ?? 0) - 24);
    if (scroller.current!.scrollTop > top) scroller.current!.scrollTop = top;
  };
  const choose = (id: string) => {
    if (id === FOR_YOU) setSuggestions(catalogue!.suggestions);
    show({ topic: id, search: "" });
  };

  /** The first new row gets the focus, because the button may be gone. */
  const showMore = () => {
    flushSync(() => setView({ ...view, count: view.count + PAGE }));
    (list.current!.children[view.count] as HTMLElement).focus({ preventScroll: true });
  };

  const actions = useStableAll<RowActions>({
    follow: ({ id }) => tree.orSay(follow(id)),
    unfollow: ({ id, title }: CatalogueFeed) => {
      const removal = unfollow(id);
      const undo = () => removal.then((removed) => restore(id, removed));
      void removal.catch(tree.offerUndo(t("feeds.removed", { title: shorten(title) }), undo));
    },
    open: (id, title) => tree.onOpen({ type: "feed", id }, title),
  });

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    commands.back.run();
  };

  return (
    <ScreenBody
      title={t("discover.title")} text={t("discover.text")} isWide
      scroller={scroller} onScroll={() => isThere && place.keepTop(scroller.current!.scrollTop)}
    >
      <div role="search" className="flex flex-wrap items-center gap-3">
        <SearchInput
          label={t("discover.search")} className="min-w-[min(16rem,100%)] flex-1"
          value={view.search} onChange={(event) => show({ search: event.target.value })} onKeyDown={onKeyDown}
        />
        <div role="group" aria-label={t("discover.languages.title")} className="flex flex-wrap gap-1">
          {languageIds.map((language) => {
            const isOn = languages.includes(language);
            return (
              <button
                key={language} type="button" aria-pressed={isOn} onKeyDown={ignoreHeldKey}
                onClick={() => {
                  toggle(language);
                  show({});
                }}
                className={cn(
                  "h-7 cursor-default rounded-full border px-2.5 text-[0.8125rem]",
                  isOn ? "border-transparent bg-accent font-medium" : "text-muted-foreground hover:bg-foreground/4",
                )}
              >
                {t(`discover.languages.${language}`)}
              </button>
            );
          })}
        </div>
      </div>
      {failed && <LoadFailed text={t("discover.load_failed")} onRetry={load} />}
      {!failed && !catalogue && <p role="status" className="text-muted-foreground">{t("discover.loading")}</p>}
      {catalogue && (
        <div ref={body} className="mt-2 grid grid-cols-[200px_minmax(0,1fr)] gap-x-8 gap-y-5 max-[1000px]:grid-cols-[minmax(0,1fr)]">
          <TopicList choices={choices} current={topic} isSearching={isSearching} onChoose={choose} />
          <section aria-labelledby="discover-list">
            <div className="mb-1.5 flex items-baseline gap-2.5">
              <h2 id="discover-list" className="text-[0.9375rem] font-semibold">
                {isSearching ? t("discover.results") : isForYou ? t("discover.suggestions") : choices.find(({ id }) => id === topic)?.name}
              </h2>
              <p role="status" className="text-xs text-muted-foreground">
                {isForYou ? t("discover.suggestions_note") : t("discover.feeds", { count: found.length })}
              </p>
            </div>
            <ul
              ref={list} data-feeds tabIndex={-1} aria-labelledby="discover-list"
              onFocus={({ target }) => {
                const index = [...list.current!.children].findIndex((row) => row.contains(target));
                const row = list.current!.children[index];
                focused.current = row ? { row, index } : null;
              }}
              onBlur={() => {
                focused.current = null;
              }}
            >
              {found.slice(0, view.count).map(({ feed }) => (
                <FeedRow
                  key={feed.id} feed={feed} icon={loaded.get(feed.followed ?? "") ?? feed.icon}
                  because={isForYou ? because(feed.id) : undefined} actions={actions}
                />
              ))}
            </ul>
            {found.length > view.count && (
              <Button size="sm" variant="outline" className="mt-3" onClick={showMore}>
                {t("home.show_more")}
              </Button>
            )}
            {isSearching && found.length === 0 && <p className="mt-2 text-muted-foreground">{t("discover.none")}</p>}
            {hasMoreElsewhere && <p className="mt-2 text-muted-foreground">{t("discover.more_in_other_languages")}</p>}
          </section>
        </div>
      )}
    </ScreenBody>
  );
}
