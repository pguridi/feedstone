import { useTranslation } from "react-i18next";
import { ArticleList } from "../home/ArticleList";
import { ArticlePane } from "../home/ArticlePane";
import { shortcutLabel } from "../keyboard/shortcuts";
import type { LayoutProps } from "./types";

/** An open article sits beside the list. */
export function ThreePanes({ list, selection, commands, Reader }: LayoutProps) {
  const { t } = useTranslation();
  return (
    <>
      <div className="w-[340px] shrink-0 border-e max-[1000px]:w-[260px]">
        <ArticleList list={list} selection={selection} commands={commands} compact />
      </div>
      <div className="min-w-0 flex-1">
        {selection.openId !== null ? (
          <ArticlePane selection={selection} commands={commands} Reader={Reader} />
        ) : (
          selection.selectedId !== null && (
            <p className="grid h-full place-items-center p-8 text-center text-muted-foreground">
              {t("layouts.nothing_open", { key: shortcutLabel("enter") })}
            </p>
          )
        )}
      </div>
    </>
  );
}
