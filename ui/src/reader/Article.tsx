import { Children, memo, type ReactNode, useMemo, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import type { ArticleView } from "@/api";
import { type Reading, textStyle } from "./appearance";
import { Blocks, OpenOriginal, spaced } from "./blocks/Blocks";
import { type ArticleActions, ArticleContext, describeArticle, useDirection } from "./blocks/context";
import { keepIds } from "./keepIds";
import { OwnWords } from "./OwnWords";
import { pageReasonKey } from "./reasons";
import { validArticle } from "./valid";

const WORDS_PER_MINUTE = 220;

type Props = { article: ArticleView; titleId: string; reading: Reading; actions: ArticleActions };

export function Article({ article: received, titleId, reading, actions }: Props) {
  const { t } = useTranslation();
  const [{ from, article }, setShown] = useState(() => ({ from: received, article: validArticle(received) }));
  if (from !== received) {
    const next = validArticle(received);
    setShown({ from: received, article: { ...next, blocks: keepIds(article.blocks, next.blocks) } });
  }
  const context = useMemo(() => ({ ...describeArticle(article), ...actions }), [article, actions]);
  return (
    <ArticleContext value={context}>
      <div className="grow px-7 pt-6 pb-24">
        <article
          lang={article.language ?? undefined}
          dir={context.direction}
          style={textStyle(reading)}
          className="mx-auto wrap-anywhere"
        >
          <Header article={article} titleId={titleId} />
          <Body article={article} />
          {article.isExcerpt && !article.pageError && (
            <OwnWords className="mt-8 flex flex-wrap items-center justify-between gap-3 border-t pt-5 font-sans text-sm">
              <p className="text-muted-foreground">{t("reader.excerpt")}</p>
              <OpenOriginal />
            </OwnWords>
          )}
        </article>
      </div>
    </ArticleContext>
  );
}

/** Apart, so that a new text size does not go through every block again. */
const Body = memo(function Body({ article }: { article: ArticleView }) {
  return <div className={spaced}><Blocks blocks={article.blocks} /></div>;
});

/** Memoised for the same reason. */
const Header = memo(function Header({ article, titleId }: { article: ArticleView; titleId: string }) {
  const { t, i18n } = useTranslation();
  const { title, authors, site, published, updated, wordCount, isExcerpt, pageError, onlyPictures, tags } = article;
  const day = new Intl.DateTimeFormat(i18n.language, { dateStyle: "long" });
  const publishedDay = published && day.format(new Date(published));
  const updatedDay = updated && day.format(new Date(updated));
  return (
    <header className="mb-[2em]">
      <h1 id={titleId} dir={useDirection({ Text: title })} className="text-[1.75em] leading-[1.18] font-semibold text-balance">{title}</h1>
      <div className="mt-4 space-y-1 font-sans text-[13px] leading-normal text-muted-foreground">
        <Facts>
          {authors.length > 0 && <span className="text-foreground"><Names names={authors} /></span>}
          <bdi>{site}</bdi>
        </Facts>
        <Facts>
          {publishedDay && <OwnWords as="bdi"><time dateTime={published}>{publishedDay}</time></OwnWords>}
          {updatedDay && updatedDay !== publishedDay && (
            <OwnWords as="bdi">
              <Trans
                i18nKey="reader.updated"
                values={{ date: updatedDay }}
                components={{ date: <time dateTime={updated} /> }}
              />
            </OwnWords>
          )}
          {wordCount > 0 && !isExcerpt && (
            <OwnWords as="bdi">{t("reader.readingTime", { minutes: Math.ceil(wordCount / WORDS_PER_MINUTE) })}</OwnWords>
          )}
        </Facts>
        {tags.length > 0 && (
          <ul className="mt-2 flex flex-wrap gap-1.5 text-xs">
            {tags.map((tag, i) => (
              <li key={i} className="max-w-full truncate rounded-full border px-2 py-0.5"><bdi>{tag}</bdi></li>
            ))}
          </ul>
        )}
      </div>
      {pageError && (
        <OwnWords className="mt-4 flex flex-wrap items-center gap-x-3 gap-y-2 font-sans text-[13px] leading-normal text-muted-foreground">
          <p>{t(pageReasonKey(pageError, onlyPictures))}</p>
          <OpenOriginal />
        </OwnWords>
      )}
    </header>
  );
});

/** The dot is outside each fact, which may have another direction. */
function Facts({ children }: { children: ReactNode }) {
  const facts = Children.toArray(children);
  if (facts.length === 0) return null;
  return (
    <div className="flex flex-wrap gap-x-1.5 [&>*+*]:before:me-1.5 [&>*+*]:before:content-['·']">
      {facts.map((fact, i) => <span key={i}>{fact}</span>)}
    </div>
  );
}

/** The names with the commas and "and" of the app's language. */
function Names({ names }: { names: string[] }) {
  const { i18n } = useTranslation();
  return new Intl.ListFormat(i18n.language)
    .formatToParts(names)
    .map(({ type, value }, i) => (type === "element" ? <bdi key={i}>{value}</bdi> : value));
}
