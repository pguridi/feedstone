import { createElement, memo, useState } from "react";
import { Toaster } from "@/components/ui/sonner";
import { CommandMenu } from "../commands/CommandMenu";
import { FeedsScreen } from "../feeds/FeedsScreen";
import { useAddFeed } from "../feeds/useAddFeed";
import { useShortcuts } from "../keyboard/useShortcuts";
import { layoutFor } from "../layouts";
import { Reader } from "../reader/Reader";
import { SettingsScreen } from "../settings/SettingsScreen";
import { useListData } from "./list";
import { type Screen, viewOf } from "./screens";
import { Sidebar } from "./Sidebar";
import { useArticles } from "./useArticles";
import { useHomeCommands } from "./useHomeCommands";
import { useSelection } from "./useSelection";

/**
 * The window: the sidebar, and the chosen screen in the chosen layout. The settings change with
 * each step of a slider, and only those who use them should render then.
 */
export const Main = memo(function Main({ layout }: { layout?: string }) {
  const [screen, setScreen] = useState<Screen>("home");
  const [isMenuOpen, setMenuOpen] = useState(false);
  const view = viewOf(screen);
  // Other screens keep Home ready.
  const articles = useArticles(view ?? "home");
  const list = useListData(articles);
  const selection = useSelection(articles);
  const { commands, offerUndo } = useHomeCommands(articles, selection, screen, setScreen);
  const adding = useAddFeed();
  const openMenu = () => setMenuOpen(true);
  useShortcuts(commands, openMenu);

  return (
    <div className="flex h-screen overflow-hidden">
      <Sidebar screen={screen} commands={commands} onOpenMenu={openMenu} />
      <main className="flex min-w-0 flex-1">
        {view ? (
          createElement(layoutFor(layout), { list, selection, commands, Reader })
        ) : screen === "feeds" ? (
          <FeedsScreen adding={adding} offerUndo={offerUndo} onStarted={commands.home.run} />
        ) : (
          <SettingsScreen />
        )}
      </main>
      <CommandMenu commands={commands} open={isMenuOpen} onOpenChange={setMenuOpen} />
      <Toaster />
    </div>
  );
});
