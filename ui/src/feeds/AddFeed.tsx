import { Loader2Icon } from "lucide-react";
import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import type { FeedInfo } from "../api";
import { useApi } from "../api/context";
import { toLink } from "./address";
import { errorText } from "./errors";

type State =
  | { is: "idle" | "adding" }
  | { is: "added" | "already_added"; title: string }
  | { is: "failed"; error: ReturnType<typeof errorText> };

/** Adds a feed by the address of its site or its own. */
export function AddFeed({ feeds, onAdded }: {
  feeds: FeedInfo[] | null;
  onAdded: () => void;
}) {
  const { t } = useTranslation();
  const api = useApi();
  const id = useId();
  const [text, setText] = useState("");
  const [state, setState] = useState<State>({ is: "idle" });
  const isAdding = state.is === "adding";
  const field = useRef<HTMLInputElement>(null);

  // Someone without feeds came here to add one. Others may be about to press a key.
  const hasArrived = useRef(false);
  useEffect(() => {
    if (!feeds || hasArrived.current) return;
    hasArrived.current = true;
    if (feeds.length === 0) field.current?.focus();
  }, [feeds]);

  const isShown = useRef(false);
  useEffect(() => {
    isShown.current = true;
    return () => void (isShown.current = false);
  }, []);

  async function add(event: FormEvent) {
    event.preventDefault();
    if (isAdding) return;
    setState({ is: "adding" });
    try {
      const feed = await api.addFeed(toLink(text));
      setState({ is: feeds?.some((known) => known.id === feed.id) ? "already_added" : "added", title: feed.title });
      setText("");
      onAdded();
    } catch (code) {
      const error = errorText(code);
      setState({ is: "failed", error });
      // So that another address takes its place.
      if (document.activeElement === field.current) field.current?.select();
      if (!isShown.current) toast.error(t(`feeds.adding_errors.${error}`));
    }
  }

  return (
    <form noValidate onSubmit={(event) => void add(event)}>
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
          onChange={(event) => {
            setText(event.target.value);
            setState({ is: "idle" });
          }}
          className="h-9 min-w-0 flex-1 rounded-md border bg-background px-3 placeholder:text-muted-foreground read-only:text-muted-foreground aria-invalid:border-destructive"
        />
        {/* It keeps the focus while it is busy, so it is not `disabled`. */}
        <Button type="submit" aria-disabled={isAdding} className="aria-disabled:opacity-50">{t("feeds.add")}</Button>
      </div>
      <p id={`${id}-hint`} className="mt-2 text-pretty text-muted-foreground">{t("feeds.hint")}</p>
      <div id={`${id}-result`} className="mt-2 wrap-anywhere">
        <p role="status" className="flex items-center gap-2 empty:hidden">
          {isAdding && (
            <>
              <Loader2Icon aria-hidden className="size-4 shrink-0 animate-spin text-primary" />
              {t("feeds.adding")}
            </>
          )}
          {(state.is === "added" || state.is === "already_added") && (
            <bdi className="line-clamp-3">{t(`feeds.${state.is}`, { title: state.title })}</bdi>
          )}
        </p>
        {state.is === "failed" && (
          <p role="alert" className="text-pretty text-destructive">{t(`feeds.adding_errors.${state.error}`)}</p>
        )}
      </div>
    </form>
  );
}
