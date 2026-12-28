import { SearchIcon } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { ListData } from "../home/list";
import type { Selection } from "../home/useSelection";

/** The field above the results. Enter and Down go to them, and Escape comes back from there. */
export function SearchField({ search, selection }: {
  search: NonNullable<ListData["search"]>;
  selection: Selection;
}) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  const { text, type, submit, isSearching, isIndexing } = search;
  const { focus, stayInField, close } = selection;

  useEffect(() => {
    // Someone who clicked into it has chosen a place in the text.
    if (focus.on !== "field" || document.activeElement === field.current) return;
    field.current!.focus();
    field.current!.select();
  }, [focus]);

  const onKeyDown = (event: KeyboardEvent) => {
    // 229: in WebKit, the Enter that ends a composition comes after it.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key !== "Enter" && event.key !== "ArrowDown") return;
    event.preventDefault();
    if (!text.trim()) return;
    submit();
    close();
  };

  return (
    <div role="search" className="shrink-0 px-5 pt-3.5">
      <div className="relative">
        <SearchIcon aria-hidden className="pointer-events-none absolute inset-y-0 start-2.5 my-auto size-4 text-muted-foreground" />
        <input
          ref={field}
          // Not "search": Escape would empty it.
          type="text"
          role="searchbox"
          dir="auto"
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          aria-label={t("search.label")}
          placeholder={t("search.label")}
          value={text}
          onChange={(event) => {
            stayInField();
            type(event.target.value);
          }}
          onFocus={stayInField}
          onKeyDown={onKeyDown}
          className="h-9 w-full rounded-md border bg-background ps-8.5 pe-3 placeholder:text-muted-foreground"
        />
      </div>
      {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="mt-1.5 min-h-4 text-xs text-pretty text-muted-foreground">
        {isSearching ? (
          <span className="animate-in delay-300 fill-mode-both fade-in-0">{t("search.searching")}</span>
        ) : (
          isIndexing && t("search.indexing")
        )}
      </p>
    </div>
  );
}
