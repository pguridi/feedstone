import { Loader2Icon } from "lucide-react";
import { type RefObject, useEffect, useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { FeedInfo } from "../api";
import { nameOf } from "./name";
import type { AddingFeed } from "./useAddFeed";

/** Adds a feed by an address, or a podcast by its name. */
export function AddFeed({ feeds, adding, field: ownField, isLeaving = false }: {
  feeds: FeedInfo[] | null;
  adding: AddingFeed;
  field?: RefObject<HTMLInputElement | null>;
  /** Whether this goes away once a feed was added, so that a message has to tell it. */
  isLeaving?: boolean;
}) {
  const { t } = useTranslation();
  const id = useId();
  const innerField = useRef<HTMLInputElement>(null);
  const field = ownField ?? innerField;
  const { text, state, podcasts, failure, type, show, submit, addPodcast, allow } = adding;
  const isAdding = state.is === "adding";
  useEffect(() => show(!isLeaving), [show, isLeaving]);

  // Someone without feeds came here to add one. Others may be about to press a key.
  const hasArrived = useRef(false);
  useEffect(() => {
    if (!feeds || hasArrived.current) return;
    hasArrived.current = true;
    if (feeds.length === 0) field.current?.focus();
  }, [feeds, field]);

  // So that another address takes the place of one that failed.
  useEffect(() => {
    if (state.is === "failed" && document.activeElement === field.current) field.current?.select();
  }, [state, field]);

  /** For what a button asks. The button goes away, so the field takes the focus. */
  function run(action: Promise<void>) {
    field.current?.focus();
    void action;
  }

  return (
    <form
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void submit(feeds);
      }}
    >
      <label htmlFor={id} className="font-medium">{t("feeds.address")}</label>
      <div className="mt-2 flex gap-2">
        <Input
          ref={field}
          id={id}
          // Not of the type "url": the browser would show its own messages, in its own language.
          dir="ltr"
          placeholder={t("feeds.placeholder")}
          value={text}
          readOnly={isAdding}
          aria-invalid={state.is === "failed"}
          aria-describedby={`${id}-hint ${id}-result`}
          onChange={(event) => type(event.target.value)}
        />
        {/* It keeps the focus while it is busy, so it is not `disabled`. */}
        <Button type="submit" aria-disabled={isAdding} className="aria-disabled:opacity-50">{t("feeds.add")}</Button>
      </div>
      <p id={`${id}-hint`} className="mt-2 text-pretty text-muted-foreground">{t("feeds.hint")}</p>
      <div id={`${id}-result`} className="mt-2 wrap-anywhere">
        {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
        <p role="status" className="flex items-center gap-2">
          {(isAdding || state.is === "searching") && (
            <>
              <Loader2Icon aria-hidden className="size-4 shrink-0 animate-spin text-primary" />
              {t(isAdding ? "feeds.adding" : "feeds.podcasts.searching")}
            </>
          )}
          {state.is === "idle" && podcasts &&
            (podcasts.length > 0 ? t("feeds.podcasts.found", { count: podcasts.length }) : t("feeds.podcasts.none"))}
          {(state.is === "added" || state.is === "already_added") && (
            <bdi className="line-clamp-3">{t(`feeds.${state.is}`, { title: nameOf(state.feed, t) })}</bdi>
          )}
        </p>
        {failure && <p role="alert" className="text-pretty text-destructive">{failure}</p>}
        {state.is === "failed" && state.reason === "blocked" && (
          <Button type="button" size="sm" variant="outline" className="mt-2" onClick={() => run(allow(feeds))}>
            {t("feeds.allow")}
          </Button>
        )}
      </div>
      {podcasts && podcasts.length > 0 && (
        <div className="mt-2">
          <ul role="list" aria-label={t("feeds.podcasts.title")} className="-mx-3">
            {podcasts.map((podcast, position) => {
              const { title, author } = podcast;
              return (
                // Two shows can have the same address.
                <li key={position} className="flex items-center gap-3 rounded-[7px] py-2 ps-3 pe-1.5 hover:bg-foreground/4">
                  <div dir="auto" className="min-w-0 flex-1 text-start">
                    <p title={title} className="truncate text-[13.5px] font-medium">{title}</p>
                    <p className="truncate text-xs text-muted-foreground">{author}</p>
                  </div>
                  <Button
                    type="button" size="sm" variant="outline" aria-disabled={isAdding} className="aria-disabled:opacity-50"
                    aria-label={t("feeds.podcasts.add_named", { title })}
                    onClick={() => run(addPodcast(podcast, feeds))}
                  >
                    {t("feeds.add")}
                  </Button>
                </li>
              );
            })}
          </ul>
          <p className="mt-1 text-xs text-muted-foreground">{t("feeds.podcasts.from")}</p>
        </div>
      )}
    </form>
  );
}
