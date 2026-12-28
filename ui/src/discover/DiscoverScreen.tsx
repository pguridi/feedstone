import { cn } from "cn";
import { SearchIcon } from "lucide-react";
import { type KeyboardEvent, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { CatalogueFeed, ReadingLanguage, Suggestion } from "../api";
import type { Commands } from "../commands/commands";
import { shorten, shortName } from "../feeds/name";
import type { TreeSource } from "../folders/Tree";
import { useStableAll } from "../hooks/useStable";
import { type Language, languageIds } from "../i18n";
import { useSettings } from "../settings/context";
import { FeedRow, type RowActions } from "./FeedRow";
import { countTopics, type Entry, find, indexCatalogue, inLanguages, inTopic } from "./filter";
import { type TopicChoice, TopicList } from "./TopicList";
import { useCatalogue } from "./useCatalogue";
import { ALL, FOR_YOU, type Place } from "./usePlace";

const none: Entry[] = [];

/** The feeds that come with the app, by topic. Only "Latest articles" and following ask a site. */
export function DiscoverScreen({ place, tree, commands, onStored }: {
  place: Place;
  tree: TreeSource;
  commands: Commands;
  /** Feeds were followed or removed. */
  onStored: () => void;
}) {
  const { t, i18n } = useTranslation();
  const { settings } = useSettings();
  const { catalogue, failed, load, follow, unfollow, restore } = useCatalogue(onStored);
  /** Null until the user changes them, for this visit only. */
  const [ownLanguages, setOwnLanguages] = useState<ReadingLanguage[] | null>(null);
  /** Those of when the list was opened, so that one that is followed stays in its place. */
  const [suggestions, setSuggestions] = useState<Suggestion[] | null>(null);
  if (catalogue && !suggestions) setSuggestions(catalogue.suggestions);

  const reading = settings?.reading.length ? settings.reading : [i18n.language as Language];
  const languages = ownLanguages ?? reading;
  const entries = useMemo(() => (catalogue ? indexCatalogue(catalogue) : none), [catalogue]);
  const readable = inLanguages(entries, languages);
  const isSearching = place.search.trim() !== "";
  const chosen = place.topic ?? FOR_YOU;
  const topic = isSearching || (chosen === FOR_YOU && !suggestions?.length) ? ALL : chosen;
  const isForYou = topic === FOR_YOU;

  const listOf = (all: Entry[]): Entry[] => {
    if (isSearching) return find(all, place.search);
    if (isForYou) return suggestions!.flatMap(({ id }) => all.find(({ feed }) => feed.id === id) ?? []);
    return topic === ALL ? all : inTopic(all, topic);
  };
  const found = listOf(readable);
  const hasMoreElsewhere = (isSearching || found.length === 0) && listOf(entries).length > found.length;

  const topics = catalogue?.topics ?? [];
  const nameOf = (id: string) => topics.find((one) => one.id === id)?.name[i18n.language as Language] ?? id;
  /** The topic on the first level whose second level is shown. */
  const opened = topics.find(({ id }) => id === topic)?.parent ?? topic;
  const counts = countTopics(readable);
  const choices: TopicChoice[] = [
    ...(isForYou || catalogue?.suggestions.length ? [{ id: FOR_YOU, name: t("discover.for_you") }] : []),
    { id: ALL, name: t("discover.all"), count: readable.length },
    ...topics
      .filter(({ parent }) => parent === null || parent === opened)
      .map(({ id, parent }) => ({ id, name: nameOf(id), count: counts.get(id) ?? 0, isBelow: parent !== null })),
  ];

  const because = (id: string): string | undefined => {
    const feeds = suggestions?.find((one) => one.id === id)?.because
      .flatMap((one) => tree.feeds.feeds?.find((feed) => feed.id === one) ?? []);
    const [first, second] = feeds?.map((feed) => shortName(feed, t)) ?? [];
    if (!first) return undefined;
    return second ? t("discover.because_both", { first, second }) : t("discover.because", { first });
  };

  const scroller = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const isThere = catalogue !== null;
  const { keepScroll, lastScroll } = place;
  useLayoutEffect(() => {
    if (isThere) scroller.current!.scrollTop = lastScroll();
  }, [isThere, lastScroll]);

  /** Another list begins at its top, without moving the topics beside it. */
  const show = (next: Parameters<Place["show"]>[0]) => {
    place.show(next);
    const top = Math.max(0, (body.current?.offsetTop ?? 0) - 24);
    if (scroller.current!.scrollTop > top) scroller.current!.scrollTop = top;
  };
  const choose = (id: string) => {
    if (id === FOR_YOU) setSuggestions(catalogue!.suggestions);
    show({ topic: id, search: "" });
  };

  /** The row that gets the focus once it is drawn, because the button may be gone. */
  const next = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (next.current === null) return;
    (list.current?.children[next.current] as HTMLElement | undefined)?.focus({ preventScroll: true });
    next.current = null;
  });

  const actions = useStableAll<RowActions>({
    follow: ({ id }) => tree.orSay(follow(id)),
    unfollow: ({ id, title }: CatalogueFeed) => {
      const removal = unfollow(id);
      const undo = () => removal.then((followed) => restore(id, followed));
      void removal.catch(tree.offerUndo(t("feeds.removed", { title: shorten(title) }), undo));
    },
    open: (id, title) => tree.onOpen({ type: "feed", id }, title),
  });

  const onKeyDown = (event: KeyboardEvent) => {
    // 229: in WebKit, the key that ends a composition comes after it.
    if (event.key !== "Escape" || event.nativeEvent.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    commands.back.run();
  };

  return (
    <ScreenBody
      title={t("discover.title")} text={t("discover.text")} isWide
      scroller={scroller} onScroll={() => isThere && keepScroll(scroller.current!.scrollTop)}
    >
      <div role="search" className="flex flex-wrap items-center gap-3">
        <div className="relative min-w-64 flex-1">
          <SearchIcon aria-hidden className="pointer-events-none absolute inset-y-0 start-2.5 my-auto size-4 text-muted-foreground" />
          <Input
            role="searchbox" dir="auto" className="ps-8.5"
            aria-label={t("discover.search")} placeholder={t("discover.search")}
            value={place.search} onChange={(event) => show({ search: event.target.value })} onKeyDown={onKeyDown}
          />
        </div>
        <div role="group" aria-label={t("discover.languages.title")} className="flex gap-1">
          {languageIds.map((language) => {
            const isOn = languages.includes(language);
            return (
              <button
                key={language} type="button" aria-pressed={isOn}
                onClick={() => {
                  setOwnLanguages(isOn ? languages.filter((one) => one !== language) : [...languages, language]);
                  show({});
                }}
                className={cn(
                  "h-7 cursor-default rounded-full border px-2.5 text-[13px]",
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
          <TopicList choices={choices} current={topic} onChoose={choose} />
          <section aria-labelledby="discover-list">
            <div className="mb-1.5 flex items-baseline gap-2.5">
              <h2 id="discover-list" className="text-[15px] font-semibold">
                {isSearching ? t("discover.results") : isForYou ? t("discover.suggestions") : choices.find(({ id }) => id === topic)?.name}
              </h2>
              <p role="status" className="text-xs text-muted-foreground">
                {isForYou ? t("discover.suggestions_note") : t("discover.feeds", { count: found.length })}
              </p>
            </div>
            <ul ref={list} data-feeds aria-labelledby="discover-list">
              {found.slice(0, place.count).map(({ feed }) => (
                <FeedRow key={feed.id} feed={feed} because={isForYou ? because(feed.id) : undefined} actions={actions} />
              ))}
            </ul>
            {found.length > place.count && (
              <Button
                size="sm" variant="outline" className="mt-3"
                onClick={() => {
                  next.current = place.count;
                  place.showMore();
                }}
              >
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
