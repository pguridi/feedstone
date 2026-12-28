import { createElement, memo, useState } from "react";
import type { ListId } from "@/api";
import { Toaster } from "@/components/ui/sonner";
import { CommandMenu } from "../commands/CommandMenu";
import { FeedsScreen } from "../feeds/FeedsScreen";
import { useAddFeed } from "../feeds/useAddFeed";
import { useShortcuts } from "../keyboard/useShortcuts";
import { layoutFor } from "../layouts";
import { Reader } from "../reader/Reader";
import { useSearch } from "../search/useSearch";
import { SettingsScreen } from "../settings/SettingsScreen";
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
  const list = useListData(articles, search, typeof screen === "object" ? screen.name : null);
  const selection = useSelection(articles);
  const unread = useUnreadCounts(articles.changes);
  const { commands, offerUndo } = useHomeCommands(articles, selection, screen, setScreen);
  const adding = useAddFeed();
  const openMenu = () => setMenuOpen(true);
  useShortcuts(commands, openMenu);

  const openList = (list: ListId, name: string) => {
    selection.close();
    setScreen({ list, name });
  };
  // Nobody loses the article that they are reading: then Home comes when it is closed.
  if (articles.isGone && selection.openId === null) {
    articles.forgetList();
    setScreen("home");
  }

  return (
    <UnreadContext value={unread}>
      <div className="flex h-screen overflow-hidden">
        <Sidebar screen={screen} commands={commands} openList={openList} onOpenMenu={openMenu} />
        <main className="flex min-w-0 flex-1">
          {view ? (
            createElement(layoutFor(layout), { list, selection, commands, Reader })
          ) : screen === "feeds" ? (
            <FeedsScreen adding={adding} offerUndo={offerUndo} />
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
