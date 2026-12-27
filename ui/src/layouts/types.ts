import type { ComponentType, ReactNode } from "react";
import type { Commands } from "../commands/commands";
import type { ListData } from "../home/list";
import type { Selection } from "../home/useSelection";

/**
 * Draws one article under a single toolbar: Back when `onBack` is given, `actions`, then its own
 * settings. Its outermost element fills the parent, scrolls, and can take the focus.
 */
export type ReaderSlot = ComponentType<{
  articleId: string;
  actions?: ReactNode;
  onBack?: () => void;
}>;

/** What every layout receives. */
export type LayoutProps = {
  list: ListData;
  selection: Selection;
  commands: Commands;
  Reader: ReaderSlot;
};
