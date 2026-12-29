import type { ComponentType, ReactNode } from "react";
import type { Commands } from "../commands/commands";
import type { ListData } from "../home/list";
import type { OtherText, Selection } from "../home/useSelection";

/**
 * Draws one article under a single toolbar: Back when `onBack` is given, `actions`, then its own
 * settings. Without `actions` while it shows another text than the article. Its outermost element fills the parent, scrolls, and can take the focus.
 */
export type ReaderSlot = ComponentType<{
  articleId: string;
  /** Buttons for the toolbar, between Back and the reading settings. */
  actions?: ReactNode;
  /** Shows Back. Left out where the list stays visible. */
  onBack?: () => void;
  /** Hears of another text in the place of the article, and gets null when that is gone. */
  onOtherText?: (other: OtherText | null) => void;
}>;

/** What every layout receives. */
export type LayoutProps = {
  list: ListData;
  selection: Selection;
  commands: Commands;
  Reader: ReaderSlot;
};
