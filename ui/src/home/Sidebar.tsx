import { cn } from "cn";
import { CommandIcon, type LucideIcon, RotateCwIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Commands } from "../commands/commands";
import { shortcutLabel } from "../keyboard/shortcuts";
import { MENU_KEY } from "../keyboard/useShortcuts";
import { useUpdates } from "../updates/useUpdates";
import type { ListId } from "../api";
import { type OpenList, type Screen, screenNames } from "./screens";

const screens = Object.keys(screenNames) as Screen[];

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
        "flex h-8 w-full cursor-default items-center gap-2.5 rounded-md px-2 text-start max-[1000px]:justify-center",
        isCurrent ? "bg-foreground/9 font-semibold" : "hover:bg-foreground/7",
      )}
    >
      <Icon aria-hidden className={cn("size-4 shrink-0", !isCurrent && "text-muted-foreground")} />
      <span className="flex-1 truncate max-[1000px]:sr-only">{name}</span>
      {hint && <span className="text-xs text-muted-foreground max-[1000px]:sr-only">{hint}</span>}
    </button>
  );
}

/** Moves between the screens. In a narrow window only the icons stay. */
export function Sidebar({ screen, commands, onOpenMenu }: {
  screen: Screen | OpenList;
  commands: Commands;
  /** Shows the list of a folder or feed. For the tree. */
  openList: (list: ListId, name: string) => void;
  onOpenMenu: () => void;
}) {
  const { t } = useTranslation();
  const { info, progress, restart } = useUpdates();
  // Settings says why it failed.
  const restartOrExplain = () => void restart().then(commands.settings.run);
  return (
    <nav
      aria-label={t("home.navigation")}
      className="flex w-52 shrink-0 flex-col gap-0.5 overflow-auto bg-sidebar px-2.5 py-3.5 text-[13px] max-[1000px]:w-13"
    >
      {screens.map((id) => (
        <Item
          key={id}
          icon={commands[id].icon}
          name={t(screenNames[id])}
          isCurrent={screen === id}
          onClick={commands[id].run}
        />
      ))}
      <span className="flex-1" />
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
