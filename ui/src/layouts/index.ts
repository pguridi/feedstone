import type { ComponentType } from "react";
import type { Settings } from "../api";
import { OneList } from "./OneList";
import { ThreePanes } from "./ThreePanes";
import type { LayoutProps } from "./types";

export type { LayoutProps, ReaderSlot } from "./types";

/** Every layout by its ID in the settings. To add one, add it here. */
export const layouts: Record<string, ComponentType<LayoutProps>> = {
  one_list: OneList,
  three_panes: ThreePanes,
} satisfies Record<Settings["layout"], ComponentType<LayoutProps>>;

/** The chosen layout, or the default one. */
export const layoutFor = (id?: string): ComponentType<LayoutProps> =>
  (id !== undefined && Object.hasOwn(layouts, id) && layouts[id]) || OneList;
