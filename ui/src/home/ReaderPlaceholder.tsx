import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { ArticleView } from "../api";
import { useApi } from "../api/context";
import type { ReaderSlot } from "../layouts/types";

/** Stands in for the reader until it exists: the toolbar and the title. */
export const ReaderPlaceholder: ReaderSlot = ({ articleId, actions, onBack }) => {
  const api = useApi();
  const { t } = useTranslation();
  const [article, setArticle] = useState<ArticleView>();

  useEffect(() => {
    let isCurrent = true;
    api.openArticle(articleId).then((next) => isCurrent && setArticle(next), () => {});
    return () => {
      isCurrent = false;
    };
  }, [api, articleId]);

  return (
    <article
      tabIndex={0}
      aria-label={article?.title}
      className="h-full overflow-y-auto outline-none"
    >
      <div className="sticky top-0 flex items-center gap-1 bg-background px-3.5 py-2">
        {onBack && <Button variant="ghost" size="sm" onClick={onBack}>{t("home.back")}</Button>}
        <span className="flex-1" />
        {actions}
      </div>
      {article?.id === articleId && (
        <div className="mx-auto max-w-[66ch] px-6 pt-6 font-serif text-lg wrap-anywhere">
          <h1 dir="auto" className="text-3xl leading-tight font-semibold">{article.title}</h1>
          <p dir="auto" className="mt-3 font-sans text-sm text-muted-foreground">{article.site}</p>
        </div>
      )}
    </article>
  );
};
