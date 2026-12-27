import { Loader2Icon } from "lucide-react";
import { type RefObject, useEffect, useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { FeedInfo } from "../api";
import { nameOf } from "./name";
import type { AddingFeed } from "./useAddFeed";

/** Adds a feed by the address of its site or its own. */
export function AddFeed({ feeds, adding, field }: {
  feeds: FeedInfo[] | null;
  adding: AddingFeed;
  field: RefObject<HTMLInputElement | null>;
}) {
  const { t } = useTranslation();
  const id = useId();
  const { text, state, type, add, show } = adding;
  const isAdding = state.is === "adding";
  useEffect(show, [show]);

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

  return (
    <form
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void add(feeds);
      }}
    >
      <label htmlFor={id} className="font-medium">{t("feeds.address")}</label>
      <div className="mt-2 flex gap-2">
        <input
          ref={field}
          id={id}
          // Not "url": the browser would show its own messages, in its own language.
          type="text"
          inputMode="url"
          dir="ltr"
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          placeholder={t("feeds.placeholder")}
          value={text}
          readOnly={isAdding}
          aria-invalid={state.is === "failed"}
          aria-describedby={`${id}-hint ${id}-result`}
          onChange={(event) => type(event.target.value)}
          className="h-9 min-w-0 flex-1 rounded-md border bg-background px-3 placeholder:text-muted-foreground read-only:text-muted-foreground aria-invalid:border-destructive"
        />
        {/* It keeps the focus while it is busy, so it is not `disabled`. */}
        <Button type="submit" aria-disabled={isAdding} className="aria-disabled:opacity-50">{t("feeds.add")}</Button>
      </div>
      <p id={`${id}-hint`} className="mt-2 text-pretty text-muted-foreground">{t("feeds.hint")}</p>
      <div id={`${id}-result`} className="mt-2 wrap-anywhere">
        {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
        <p role="status" className="flex items-center gap-2">
          {isAdding && (
            <>
              <Loader2Icon aria-hidden className="size-4 shrink-0 animate-spin text-primary" />
              {t("feeds.adding")}
            </>
          )}
          {(state.is === "added" || state.is === "already_added") && (
            <bdi className="line-clamp-3">{t(`feeds.${state.is}`, { title: nameOf(state.feed, t) })}</bdi>
          )}
        </p>
        {state.is === "failed" && (
          <p role="alert" className="text-pretty text-destructive">{t(`feeds.adding_errors.${state.error}`)}</p>
        )}
      </div>
    </form>
  );
}
