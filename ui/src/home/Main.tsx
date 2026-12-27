import { createElement, useState } from "react";
import { useTranslation } from "react-i18next";
import { Toaster } from "@/components/ui/sonner";
import { CommandMenu } from "../commands/CommandMenu";
import { useShortcuts } from "../keyboard/useShortcuts";
import { layoutFor } from "../layouts";
import { useListData } from "./list";
import { ReaderPlaceholder } from "./ReaderPlaceholder";
import { type Screen, screenNames, viewOf } from "./screens";
import { Sidebar } from "./Sidebar";
import { useArticles } from "./useArticles";
import { useHomeCommands } from "./useHomeCommands";
import { useSelection } from "./useSelection";

/** The window: the sidebar, and the chosen screen in the chosen layout. */
export function Main({ layout }: { layout?: string }) {
  const { t } = useTranslation();
  const [screen, setScreen] = useState<Screen>("home");
  const [isMenuOpen, setMenuOpen] = useState(false);
  const view = viewOf(screen);
  // Other screens keep Home ready.
  const articles = useArticles(view ?? "home");
  const list = useListData(articles);
  const selection = useSelection(articles);
  const { commands } = useHomeCommands(articles, selection, screen, setScreen);
  const openMenu = () => setMenuOpen(true);
  useShortcuts(commands, openMenu);

  return (
    <div className="flex h-screen overflow-hidden">
      <Sidebar screen={screen} commands={commands} onOpenMenu={openMenu} />
      <main className="flex min-w-0 flex-1">
        {view ? (
          createElement(layoutFor(layout), { list, selection, commands, Reader: ReaderPlaceholder })
        ) : (
          <div className="p-8">
            <h1 className="text-lg font-semibold">{t(screenNames[screen])}</h1>
            <p className="mt-2 text-muted-foreground">{t("home.not_ready")}</p>
          </div>
        )}
      </main>
      <CommandMenu commands={commands} open={isMenuOpen} onOpenChange={setMenuOpen} />
      <Toaster />
    </div>
  );
}
