import { cn } from "cn";
import { CommandIcon, type LucideIcon, RotateCwIcon } from "lucide-react";
import { SCROLLER } from "@/components/scroller";
import type { Ref } from "react";
import { useTranslation } from "react-i18next";
import type { Commands } from "../commands/commands";
import { shortcutLabel } from "../keyboard/shortcuts";
import { MENU_KEY } from "../keyboard/useShortcuts";
import { useUpdates } from "../updates/useUpdates";
import { Tree, type TreeSource } from "../folders/Tree";
import { useIsWide } from "../hooks/useIsWide";
import { type OpenList, type Screen, screenNames } from "./screens";

/** What stands above the folders and feeds, and what stands below them. */
const above: Screen[] = ["home", "saved", "search", "discover"];
const below: Screen[] = ["feeds", "settings"];

function Item({ icon: Icon, name, hint, isCurrent, onClick }: {
  icon: LucideIcon;
  name: string;
  hint?: string;
  isCurrent?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={name}
      aria-current={isCurrent ? "page" : undefined}
      onClick={onClick}
      className={cn(
        "flex h-8 w-full shrink-0 cursor-default items-center gap-2.5 rounded-md px-2 text-start max-[1000px]:justify-center",
        isCurrent ? "bg-foreground/9 font-semibold" : "hover:bg-foreground/7",
      )}
    >
      <Icon aria-hidden className={cn("size-4 shrink-0", !isCurrent && "text-muted-foreground")} />
      <span className="flex-1 truncate max-[1000px]:sr-only">{name}</span>
      {hint && <span className="text-xs text-muted-foreground max-[1000px]:sr-only">{hint}</span>}
    </button>
  );
}

/**
 * Moves between the screens, the folders and the feeds. Only those scroll, so the rest is always in
 * view. In a narrow window only the icons stay, and the Feeds screen has the tree.
 */
export function Sidebar({ ref, screen, commands, tree, onOpenMenu }: {
  ref: Ref<HTMLElement>;
  screen: Screen | OpenList;
  commands: Commands;
  tree: TreeSource;
  onOpenMenu: () => void;
}) {
  const { t } = useTranslation();
  const { info, progress, restart } = useUpdates();
  // Settings says why it failed.
  const restartOrExplain = () => void restart().then(commands.settings.run);
  const hasTree = useIsWide() && Boolean(tree.feeds.feeds?.length) && (tree.folders.tree !== null || tree.folders.failed);
  const item = (id: Screen) => (
    <Item
      key={id}
      icon={commands[id].icon}
      name={t(screenNames[id])}
      isCurrent={screen === id}
      onClick={commands[id].run}
    />
  );
  return (
    <nav
      ref={ref}
      aria-label={t("home.navigation")}
      className="flex w-52 shrink-0 flex-col gap-0.5 overflow-auto bg-sidebar px-2.5 py-3.5 text-[0.8125rem] max-[1000px]:w-13"
    >
      {above.map(item)}
      {hasTree && (
        <div {...{ [SCROLLER]: "" }} className="-me-2 my-2 min-h-14 flex-1 overflow-auto pe-2">
          <Tree source={tree} list={typeof screen === "object" ? screen.list : null} aria-label={t("folders.tree")} />
        </div>
      )}
      {below.map(item)}
      {!hasTree && <span className="flex-1" />}
      {info?.ready && progress.is !== "restarting" && (
        <Item icon={RotateCwIcon} name={t("updates.restart")} onClick={restartOrExplain} />
      )}
      {progress.is === "restarting" && (
        <p role="status" className="px-2 py-1 text-pretty text-muted-foreground max-[1000px]:sr-only">
          {t("updates.restarting")}
        </p>
      )}
      <Item icon={CommandIcon} name={t("commands.title")} hint={shortcutLabel(MENU_KEY)} onClick={onOpenMenu} />
    </nav>
  );
}
