import { createElement, memo, useState } from "react";
import type { ListId } from "@/api";
import { Toaster } from "@/components/ui/sonner";
import { CommandMenu } from "../commands/CommandMenu";
import { FeedsScreen } from "../feeds/FeedsScreen";
import { useAddFeed } from "../feeds/useAddFeed";
import { useCheckTotal } from "../feeds/useCheckTotal";
import { useShortcuts } from "../keyboard/useShortcuts";
import { layoutFor } from "../layouts";
import { Reader } from "../reader/Reader";
import { useSearch } from "../search/useSearch";
import { SettingsScreen } from "../settings/SettingsScreen";
import { StartScreen } from "../starter/StartScreen";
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
export const Main = memo(function Main({ layout }: { layout?: string }) {
  const [screen, setScreen] = useState<Screen | OpenList>("home");
  const [isMenuOpen, setMenuOpen] = useState(false);
  const view = viewOf(screen);
  // Other screens keep Home ready.
  const search = useSearch();
  const articles = useArticles(view ?? "home", search.query);
  const selection = useSelection(articles);
  const { unread, inFolders } = useUnreadCounts(articles.changes);
  const list = useListData(articles, search, typeof screen === "object" ? screen.name : null, inFolders);
  const checkTotal = useCheckTotal(unread?.unchecked);
  const { commands, offerUndo, markAllDone } = useHomeCommands(articles, selection, screen, setScreen);
  const adding = useAddFeed(() => void articles.reload());
  const openMenu = () => setMenuOpen(true);
  useShortcuts(commands, openMenu);

  const openList = (list: ListId, name: string) => {
    selection.close();
    setScreen({ list, name });
  };
  // Nobody loses the article that they are reading: then Home comes when it is closed.
  if (articles.isGone && selection.openId === null) setScreen("home");

  // Nobody loses the article that they are reading.
  const needsFeeds = view === "home" && list.empty && articles.feeds?.length === 0 && selection.openId === null;
  /** The first feeds were chosen, and their articles are on their way. */
  const onStarted = () => {
    commands.home.run();
    void articles.reload();
  };

  return (
    <UnreadContext value={unread}>
      <div className="flex h-screen overflow-hidden">
        <Sidebar screen={screen} commands={commands} openList={openList} onOpenMenu={openMenu} />
        <main className="flex min-w-0 flex-1">
          {needsFeeds ? (
            <StartScreen adding={adding} onStarted={onStarted} />
          ) : view ? (
            createElement(layoutFor(layout), { list, selection, commands, Reader })
          ) : screen === "feeds" ? (
            <FeedsScreen
              adding={adding}
              checkTotal={checkTotal}
              offerUndo={offerUndo}
              onDoneAll={markAllDone}
              onStarted={onStarted}
            />
          ) : (
            <SettingsScreen />
          )}
        </main>
        <CommandMenu commands={commands} open={isMenuOpen} onOpenChange={setMenuOpen} />
        <Toaster />
      </div>
    </UnreadContext>
  );
});
