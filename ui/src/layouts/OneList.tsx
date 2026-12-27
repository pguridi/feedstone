import { ArticleList } from "../home/ArticleList";
import { ArticlePane } from "../home/ArticlePane";
import type { LayoutProps } from "./types";

/** An open article takes the place of the list. The list stays below it, to keep its place. */
export function OneList({ list, selection, commands, Reader }: LayoutProps) {
  const isOpen = selection.openId !== null;
  return (
    <div className="relative min-w-0 flex-1">
      <div inert={isOpen} className={isOpen ? "invisible h-full" : "h-full"}>
        <ArticleList list={list} selection={selection} commands={commands} />
      </div>
      {isOpen && (
        <div className="absolute inset-0 bg-background">
          <ArticlePane selection={selection} commands={commands} Reader={Reader} onBack={commands.back.run} />
        </div>
      )}
    </div>
  );
}
