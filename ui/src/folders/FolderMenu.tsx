import { useTranslation } from "react-i18next";
import { RowMenu, type RowMenuProps } from "@/components/RowMenu";
import { DropdownMenuItem, DropdownMenuSeparator, DropdownMenuShortcut } from "@/components/ui/dropdown-menu";
import { shortcutLabel } from "../keyboard/shortcuts";
import type { Step } from "./nodes";

const steps = {
  [-1]: { name: "folders.move_up", keys: "Alt+ArrowUp", shortcut: "alt+arrowup" },
  1: { name: "folders.move_down", keys: "Alt+ArrowDown", shortcut: "alt+arrowdown" },
} as const;

/** What can be done with the place of a folder or a feed. */
export function PlaceItems({ inset, canMoveUp, canMoveDown, canMoveTo, onMove, onMoveTo, onRemovePlace }: {
  inset?: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  canMoveTo: boolean;
  onMove: (by: Step) => void;
  onMoveTo: () => void;
  /** Only for a feed that also stands elsewhere. */
  onRemovePlace?: () => void;
}) {
  const { t } = useTranslation();
  const step = (by: 1 | -1, enabled: boolean) => {
    const { name, keys, shortcut } = steps[by];
    return (
      <DropdownMenuItem inset={inset} disabled={!enabled} aria-keyshortcuts={keys} onSelect={() => onMove(by)}>
        {t(name)}
        <DropdownMenuShortcut aria-hidden className="tracking-normal">{shortcutLabel(shortcut)}</DropdownMenuShortcut>
      </DropdownMenuItem>
    );
  };
  return (
    <>
      <DropdownMenuSeparator />
      {step(-1, canMoveUp)}
      {step(1, canMoveDown)}
      <DropdownMenuItem inset={inset} disabled={!canMoveUp} onSelect={() => onMove("top")}>{t("folders.move_top")}</DropdownMenuItem>
      <DropdownMenuItem inset={inset} disabled={!canMoveTo} onSelect={onMoveTo}>{t("folders.move_to")}</DropdownMenuItem>
      {onRemovePlace && <DropdownMenuItem inset={inset} onSelect={onRemovePlace}>{t("folders.remove_place")}</DropdownMenuItem>}
    </>
  );
}

/** What can be done with a folder. */
export function FolderMenu({ title, place, isOpen, onSetAllOpen, onRename, onDoneAll, onCreate, onRemove, ...menu }: RowMenuProps & {
  title: string;
  place: Parameters<typeof PlaceItems>[0];
  isOpen: boolean;
  /** Closes or opens every folder: the opposite of what this one is. */
  onSetAllOpen: (isOpen: boolean) => void;
  onRename: () => void;
  onDoneAll: () => void;
  /** Not for a folder at the last level. */
  onCreate?: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  return (
    <RowMenu title={title} width="w-60" {...menu}>
      <DropdownMenuItem onSelect={onRename}>{t("feeds.menu.rename")}</DropdownMenuItem>
      <DropdownMenuItem onSelect={onDoneAll}>{t("commands.names.done_all")}</DropdownMenuItem>
      {onCreate && <DropdownMenuItem onSelect={onCreate}>{t("folders.new_inside")}</DropdownMenuItem>}
      <PlaceItems {...place} />
      <DropdownMenuSeparator />
      <DropdownMenuItem onSelect={() => onSetAllOpen(!isOpen)}>{t(isOpen ? "folders.close_all" : "folders.open_all")}</DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuItem onSelect={onRemove}>{t("folders.remove")}</DropdownMenuItem>
    </RowMenu>
  );
}
