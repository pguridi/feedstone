import { cn } from "cn";
import { Children, memo, type ReactNode, useMemo, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import type { ArticleSource, ArticleView } from "@/api";
import { SiteIcon } from "@/components/SiteIcon";
import { folded } from "@/components/search";
import { articleName } from "@/home/name";
import { useMaybePlayer } from "@/player/context";
import { useTopicList } from "@/topics/list";
import { PlayButton } from "@/player/PlayButton";
import { episodeOf } from "@/player/tracks";
import { type Reading, textStyle } from "./appearance";
import { Blocks, OpenOriginal, spaced } from "./blocks/Blocks";
import { visibleAddress } from "./blocks/address";
import { type ArticleActions, ArticleContext, describeArticle, useArticle, useDirection } from "./blocks/context";
import { OpenLink } from "./blocks/Inlines";
import { Comment } from "./Comment";
import { keepIds } from "./keepIds";
import { titleLook } from "./looks";
import { OwnWords } from "./OwnWords";
import { pageReasonKey } from "./reasons";
import { validArticle } from "./valid";
import { VersionLine } from "./Versions";

const WORDS_PER_MINUTE = 220;

type Props = { article: ArticleView; titleId: string; reading: Reading; actions: ArticleActions };

export function Article({ article: received, titleId, reading, actions }: Props) {
  const { t } = useTranslation();
  const [{ from, article }, setShown] = useState(() => ({ from: received, article: validArticle(received) }));
  if (from !== received) {
    const next = validArticle(received);
    const comment = next.comment && { ...next.comment, blocks: keepIds(article.comment?.blocks ?? [], next.comment.blocks) };
    setShown({ from: received, article: { ...next, comment, blocks: keepIds(article.blocks, next.blocks) } });
  }
  return (
    <Sheet article={article} reading={reading} actions={actions}>
      {article.comment && <Comment key={article.id} comment={article.comment} />}
      <Header article={article} titleId={titleId} />
      <Body article={article} />
      {article.isExcerpt && !article.pageError && (
        <OwnWords className="mt-8 flex flex-wrap items-center justify-between gap-3 border-t pt-5 font-sans text-sm">
          <p className="text-muted-foreground">{t("reader.excerpt")}</p>
          <OpenOriginal />
        </OwnWords>
      )}
    </Sheet>
  );
}

/** The element for the text of an article, and what its parts need to know. */
export function Sheet({ article, reading, actions, children }: Omit<Props, "titleId"> & { children: ReactNode }) {
  const context = useMemo(() => ({ ...describeArticle(article), ...actions }), [article, actions]);
  return (
    <ArticleContext value={context}>
      <div className="grow px-7 pt-6 pb-24 @max-narrow:px-4">
        <article
          lang={article.language ?? undefined}
          dir={context.direction}
          style={textStyle(reading)}
          className="mx-auto wrap-anywhere"
        >
          {children}
        </article>
      </div>
    </ArticleContext>
  );
}

/** Apart, so that a new text size does not go through every block again. */
const Body = memo(function Body({ article }: { article: ArticleView }) {
  return <div className={spaced}><Blocks blocks={article.blocks} /></div>;
});

/** Memoised for the same reason. `changed` takes the place of the title. */
export const Header = memo(function Header({ article, titleId, changed }: { article: ArticleView; titleId?: string; changed?: ReactNode }) {
  const { t, i18n } = useTranslation();
  const { title, opening, authors, site, published, updated, wordCount, isExcerpt, pageError, missing, sources, icon } = article;
  const day = new Intl.DateTimeFormat(i18n.language, { dateStyle: "long" });
  const publishedDay = published && day.format(new Date(published));
  const updatedDay = updated && day.format(new Date(updated));
  const list = useTopicList();
  const topics = article.topics.flatMap((id) => list.get(id) ?? []);
  const topicNames = topics.map(({ name }) => folded(name));
  const tags = article.tags.filter((tag) => !topicNames.includes(folded(tag.trim())));
  const titleDirection = useDirection({ Text: title || opening });
  return (
    <header className="@container mb-[2em]">
      {changed ?? <h1 id={titleId} dir={titleDirection} className={title ? cn(titleLook, "text-balance") : "sr-only"}>
        {articleName(title || opening, t)}
      </h1>}
      <Episode article={article} />
      <div className="mt-4 space-y-1 font-sans text-[13px] leading-normal text-muted-foreground">
        {authors.length > 0 && <div className="text-foreground"><Names names={authors} /></div>}
        {site && (
          <bdi className="flex w-fit max-w-full gap-1.5">
            {/* As high as the first line of a long name. */}
            <span className="flex h-[1lh] items-center"><SiteIcon file={icon} name={site} size={16} /></span>
            <bdi className="min-w-0">{site}</bdi>
          </bdi>
        )}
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
        {!article.history.waiting && <VersionLine history={article.history} />}
        <Sources sources={sources} site={site} />
        {topics.length + tags.length > 0 && (
          <ul className="mt-2 flex flex-wrap gap-1.5 text-xs">
            {topics.map(({ id, name }) => (
              <li key={id} className="max-w-full truncate rounded-full border border-transparent bg-accent px-2 py-0.5 text-accent-foreground">
                <OwnWords as="bdi"><span className="sr-only">{t("reader.topic")} </span><bdi>{name}</bdi></OwnWords>
              </li>
            ))}
            {tags.map((tag, i) => (
              <li key={i} className="max-w-full truncate rounded-full border px-2 py-0.5"><bdi>{tag}</bdi></li>
            ))}
          </ul>
        )}
        {article.history.waiting && <VersionLine history={article.history} />}
      </div>
      {pageError && (
        <OwnWords className="mt-4 flex flex-wrap items-center gap-x-3 gap-y-2 font-sans text-[13px] leading-normal text-muted-foreground">
          <p>{t(pageReasonKey(pageError, missing))}</p>
          <OpenOriginal />
        </OwnWords>
      )}
    </header>
  );
});

/** The button that plays the episode of the article. */
function Episode({ article }: { article: ArticleView }) {
  const player = useMaybePlayer();
  const track = episodeOf(article);
  if (!player || !track) return null;
  return (
    <OwnWords className="mt-4 font-sans">
      <PlayButton player={player} track={track} position={article.episode?.position} />
    </OwnWords>
  );
}

/** Who has the article, and where people talk about it. Nothing when that is only the site above. */
function Sources({ sources, site }: { sources: ArticleSource[]; site: string }) {
  const { t } = useTranslation();
  const shown = sources
    .map((source, position) => {
      const address = source.discussion && visibleAddress(source.discussion);
      return { source, position, address, name: source.title || address };
    })
    .filter(({ name }) => name);
  if (shown.length < 2 && !shown[0]?.address) return null;
  /** The site above is the only source, so its name is there already. */
  const isKnown = shown.length === 1 && shown[0]!.name === site;
  return (
    <OwnWords>
      <ul aria-label={t("reader.sources")} className={cn("flex flex-wrap gap-x-1.5", dotted)}>
        {shown.map(({ position, name, ...shown }) => (
          <li key={position}><Source position={position} name={isKnown ? null : name} {...shown} /></li>
        ))}
      </ul>
    </OwnWords>
  );
}

/** The address is null when the discussion cannot be opened, and the name when it stands above. */
function Source({ source: { discussion, points }, position, address, name }: {
  source: ArticleSource;
  position: number;
  address: string | null;
  name: string | null;
}) {
  const { t } = useTranslation();
  const { openDiscussion } = useArticle();
  const components = { source: <bdi>{name}</bdi> };
  const text = name === null ? (
    points !== null ? t("reader.points_only", { count: points }) : t("reader.discussion_only")
  ) : points !== null ? (
    <Trans
      i18nKey="reader.points"
      count={points}
      components={components}
    />
  ) : address ? (
    <Trans i18nKey="reader.discussion" components={components} />
  ) : (
    components.source
  );
  if (!discussion || !address) return text;
  return <OpenLink address={address} onOpen={() => openDiscussion(position, discussion)}>{text}</OpenLink>;
}

/** A dot between things in a row. */
const dotted = "[&>*+*]:before:me-1.5 [&>*+*]:before:content-['·']";

/** The dot is outside each fact, which may have another direction. */
function Facts({ children }: { children: ReactNode }) {
  const facts = Children.toArray(children);
  if (facts.length === 0) return null;
  return (
    <div className={cn("flex flex-wrap gap-x-1.5", dotted)}>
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
