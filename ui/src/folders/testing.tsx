import { screen, within } from "@testing-library/react";
import type { Api, TreeNode } from "../api";
import { sampleFeed } from "../api/sample-articles";
import i18n from "../i18n";

export const sidebar = () => within(screen.getByRole("navigation"));
export const tree = () => sidebar().getByRole("tree");
/** The rows of the sidebar, in their order. */
export const rows = () => within(tree()).queryAllByRole("treeitem");

/** The name of a row, without its number. */
export const nameOf = (row: Element) => row.querySelector("[title]")!.textContent!;
/** The rows as text, with a dash for each level below the first. */
export const outline = () => rows().map((row) => "-".repeat(Number(row.getAttribute("aria-level")) - 1) + nameOf(row));

/** The rows with this name, once the tree is there. */
export const named = async (name: string) => {
  await sidebar().findAllByRole("treeitem");
  return rows().filter((row) => nameOf(row) === name);
};
export const row = async (name: string) => (await named(name))[0]!;

/** The button that opens the menu of a row. */
export const optionsOf = (row: HTMLElement) =>
  within(row).getByRole("button", { name: i18n.t("feeds.menu.open", { title: nameOf(row) }) });

/** An app with this many feeds, all at the top level. */
export function manyFeeds(count: number): Pick<Api, "feeds" | "folders"> {
  const feeds = Array.from({ length: count }, (_, i) => sampleFeed(`many-${i}`, `Feed number ${i}`));
  const tree = feeds.map(({ id }): TreeNode => ({ type: "feed", id: `place-${id}`, feedId: id }));
  return { feeds: async () => feeds, folders: async () => tree };
}
