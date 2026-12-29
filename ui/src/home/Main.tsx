import { createElement, memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import type { Interval, ListId } from "@/api";
import { useApi } from "@/api/context";
import { retryMissing } from "@/components/missing";
import { Toaster } from "@/components/ui/sonner";
import { CommandMenu } from "../commands/CommandMenu";
import { DiscoverScreen } from "../discover/DiscoverScreen";
import { makePlace, PAGE } from "../discover/place";
import { FeedsScreen } from "../feeds/FeedsScreen";
import { nameOf } from "../feeds/name";
import { useAddFeed } from "../feeds/useAddFeed";
import { useCheckTotal } from "../feeds/useCheckTotal";
import { useFeeds } from "../feeds/useFeeds";
import { useMoveFeeds } from "../feeds/useMoveFeeds";
import { useStopped } from "../feeds/useStopped";
import { WithoutTopic } from "../feeds/WithoutTopic";
import { findNode, folderTitle } from "../folders/nodes";
import type { TreeSource } from "../folders/Tree";
import { useTree } from "../folders/useTree";
import { useShortcuts } from "../keyboard/useShortcuts";
import { layoutFor } from "../layouts";
import { PlayerContext } from "../player/context";
import { PlayerBar } from "../player/PlayerBar";
import { usePlayer } from "../player/usePlayer";
import { Reader } from "../reader/Reader";
import { useSearch } from "../search/useSearch";
import { SettingsScreen } from "../settings/SettingsScreen";
import { StartScreen } from "../starter/StartScreen";
import { useStart } from "../starter/useStart";
import { TopicListContext, useNamedTopics } from "../topics/list";
import { useTopics } from "../topics/useTopics";
import { useListData } from "./list";
import { type OpenList, type Screen, viewOf } from "./screens";
import { Sidebar } from "./Sidebar";
import { useArticles } from "./useArticles";
import { useHomeCommands } from "./useHomeCommands";
import { useSelection } from "./useSelection";
import { UnreadContext, useUnreadCounts } from "./useUnread";

/**
 * The window: the sidebar, and the chosen screen in the chosen layout. The settings change with
 * each step of a slider, and only those who use them should render then.
 */
export const Main = memo(function Main({ layout, hasPictures = true, interval, closedFolders, onClosedFolders }: {
  layout?: string;
  /** Whether lists show pictures. */
  hasPictures?: boolean;
  /** That of the app, as it is stored. */
  interval?: Interval;
  /** Those that were closed when the app ended. */
  closedFolders?: string[];
  onClosedFolders?: (ids: string[]) => void;
}) {
  const { t } = useTranslation();
  const api = useApi();
  useEffect(() => {
    const stop = api.onPicturesChanged(retryMissing);
    return () => {
      stop();
      retryMissing();
    };
  }, [api]);
  const [screen, setScreen] = useState<Screen | OpenList>("home");
  /** Whether Feeds shows only those without a topic. */
  const [isWithoutTopic, setWithoutTopic] = useState(false);
  /** The only way to another screen. */
  const goTo = (next: Screen | OpenList) => {
    setScreen(next);
    setWithoutTopic(false);
  };
  const [isMenuOpen, setMenuOpen] = useState(false);
  const view = viewOf(screen);
  const search = useSearch();
  const chosenTopics = useTopics(() => void reload());
  const { topics } = chosenTopics;
  // Other screens keep Home ready.
  const articles = useArticles(view ?? "home", search.query, view === null || chosenTopics.isStoring);
  const selection = useSelection(articles);
  const folders = useTree(() => void reload(), closedFolders, onClosedFolders);
  const { tree, inFolders } = folders;
  const { unread, reload: countAgain } = useUnreadCounts(articles.changes, inFolders);
  const feeds = useFeeds(() => void reload(), interval);
  const topicList = useNamedTopics(topics?.all);
  /** For every change that shows in more than one place. */
  const reload = (options?: { isStale: boolean }) => {
    countAgain();
    return Promise.all([articles.reload(options), feeds.load(), folders.load(), chosenTopics.load()]);
  };

  /** The name of an open list as it is now. One that is just gone keeps the last one. */
  const nameNow = ({ list, name }: OpenList) => {
    if (list.type === "folder") {
      const folder = tree && findNode(tree, list.id);
      return folder?.type === "folder" ? folderTitle(folder.name, t) : name;
    }
    const feed = feeds.feeds?.find(({ id }) => id === list.id);
    return feed ? nameOf(feed, t) : name;
  };
  const checkTotal = useCheckTotal(unread?.unchecked);
  const listData = useListData({ ...articles, reload }, search, typeof screen === "object" ? nameNow(screen) : null, feeds, inFolders, checkTotal, chosenTopics.chosen.length > 0);
  const list = { ...listData, hasPictures };
  const { player, track } = usePlayer();
  const { commands, offerUndo, fail, orSay, markAllDone, openOriginal } =
    useHomeCommands(articles, selection, screen, goTo, reload, track && player);
  /** The other screens have no reader. They keep Home ready, so it is there. */
  const openPlaying = () => {
    if (!track) return;
    if (!view) goTo("home");
    selection.openCard(track.card);
  };
  const sidebar = useRef<HTMLElement>(null);
  /** The name of the screen, or the first one when the open folder or feed is not shown there. */
  const focusName = () => {
    const names = sidebar.current!;
    (names.querySelector<HTMLElement>("[aria-current=page]") ?? names.querySelector("button")!).focus();
  };
  const closePlayer = () => {
    // A list or an article then takes the focus from it.
    focusName();
    if (view) selection.refocus();
    player.close();
  };
  const adding = useAddFeed(() => void reload());
  /** Opens a screen from a button that goes away with the focus. */
  const leaveFor = (screen: "home" | "discover" | "feeds") => {
    flushSync(commands[screen].run);
    focusName();
  };
  /** Feeds were added. Who still sees the form for the first ones goes to their articles. */
  const onAdded = (isLeaving: boolean) => {
    if (isLeaving) leaveFor("home");
    // The feeds can be there before the answer. Then the form is gone already, with the focus.
    else if (document.activeElement === document.body) focusName();
    void reload();
  };
  const moving = useMoveFeeds(onAdded);
  const stopped = useStopped(feeds, { offerUndo, fail }, reload);
  const starting = useStart(onAdded, () => leaveFor("discover"), chosenTopics.store);
  const [discover] = useState(makePlace);
  const showInDiscover = (topic: string) => {
    discover.keepView({ topic, search: "", count: PAGE });
    discover.keepTop(0);
    leaveFor("discover");
  };
  const without = useMemo(() => new Set(topics?.without), [topics?.without]);
  const showWithoutTopic = () => {
    leaveFor("feeds");
    setWithoutTopic(true);
  };
  const openMenu = () => setMenuOpen(true);
  useShortcuts(commands, openMenu);

  const openList = (list: ListId, name: string) => {
    selection.close();
    goTo({ list, name });
  };
  const source: TreeSource = { folders, feeds, offerUndo, orSay, onDoneAll: markAllDone, onOpen: openList };
  // Nobody loses the article that they are reading: then Home comes when it is closed.
  if (articles.isGone && selection.openId === null) goTo("home");

  // Nobody loses the article that they are reading.
  const needsFeeds = view === "home" && list.empty && feeds.feeds?.length === 0 && selection.openId === null;
  // The first feed takes the place of the form that had the focus. An article takes it by itself, and until
  // there is one it is on the name of the screen.
  const neededFeeds = useRef(needsFeeds);
  useLayoutEffect(() => {
    if (neededFeeds.current && !needsFeeds && view === "home" && document.activeElement === document.body) focusName();
    neededFeeds.current = needsFeeds;
  });

  return (
    <UnreadContext value={unread}>
      <TopicListContext value={topicList}>
        <PlayerContext value={player}>
          <div className="flex h-screen overflow-hidden">
            <Sidebar ref={sidebar} screen={screen} commands={commands} tree={source} onOpenMenu={openMenu} />
            <div className="grid min-w-0 flex-1 grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)_auto]">
              <main className="col-start-1 row-start-1 flex min-h-0 min-w-0">
                {needsFeeds ? (
                  <StartScreen adding={adding} moving={moving} starting={starting} />
                ) : view ? (
                  createElement(layoutFor(layout), { list, selection, commands, Reader })
                ) : screen === "discover" ? (
                  <DiscoverScreen place={discover} startLanguages={starting.languages[0]} tree={source} commands={commands} onStored={() => void reload()} />
                ) : screen === "feeds" && isWithoutTopic ? (
                  <WithoutTopic tree={source} without={without} onShowAll={() => leaveFor("feeds")} />
                ) : screen === "feeds" ? (
                  <FeedsScreen
                    tree={source}
                    adding={adding}
                    moving={moving}
                    starting={starting}
                    stopped={stopped}
                    checkTotal={checkTotal}
                  />
                ) : (
                  <SettingsScreen topics={{ choice: chosenTopics, feeds: feeds.feeds, onFind: showInDiscover, onShowWithout: showWithoutTopic }} />
                )}
              </main>
              {track && (
                <PlayerBar
                  player={player}
                  track={track}
                  commands={commands}
                  onOpen={openPlaying}
                  onClose={closePlayer}
                  onOpenOriginal={() => openOriginal(track.articleId)}
                />
              )}
              {/* The messages stand over `main`, where `contain` keeps them, so that they do not cover the player.
                  They come after it, because Tab goes back from a message to where it came from. */}
              <div className="pointer-events-none z-60 col-start-1 row-start-1 contain-layout [&_[data-sonner-toast]]:pointer-events-auto">
                <Toaster />
              </div>
            </div>
            <CommandMenu commands={commands} open={isMenuOpen} onOpenChange={setMenuOpen} />
          </div>
        </PlayerContext>
      </TopicListContext>
    </UnreadContext>
  );
});
