import { SearchIcon } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Input } from "@/components/ui/input";
import type { ListData } from "../home/list";
import type { Selection } from "../home/useSelection";

/**
 * The field above the results. Enter and Down go to them, as
 * soon as they are there, and Escape comes back.
 */
export function SearchField({ search, selection }: {
  search: NonNullable<ListData["search"]>;
  selection: Selection;
}) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  const { text, type, submit, isSearching, isStillSearching, isIndexing, hasNext, found } = search;
  const { focus, openId, stayInField, close } = selection;

  useEffect(() => {
    // Someone who clicked into it has chosen a place in the text.
    if (focus.on !== "field" || document.activeElement === field.current) return;
    field.current!.focus();
    field.current!.select();
  }, [focus]);

  /** Whether to go to the results once they are there. Until then the list has older ones. */
  const isWaiting = useRef(false);
  useEffect(() => {
    if (!isWaiting.current || found === null) return;
    isWaiting.current = false;
    if (found > 0) close();
  });

  const onKeyDown = (event: KeyboardEvent) => {
    // 229: in WebKit, the Enter that ends a composition comes after it.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape" && openId !== null) {
      // The article beside it goes, and the text stays.
      event.preventDefault();
      return close("field");
    }
    if (event.key !== "Enter" && event.key !== "ArrowDown") return;
    event.preventDefault();
    if (!text.trim()) return;
    submit();
    if (found) close();
    else isWaiting.current = found === null;
  };

  return (
    <div role="search" className="shrink-0 px-5 pt-3.5">
      <div className="relative">
        <SearchIcon aria-hidden className="pointer-events-none absolute inset-y-0 start-2.5 my-auto size-4 text-muted-foreground" />
        <Input
          ref={field}
          // Not of the type "search": Escape would empty it.
          role="searchbox"
          dir="auto"
          aria-label={t("search.label")}
          placeholder={t("search.label")}
          value={text}
          onChange={(event) => {
            isWaiting.current = false;
            stayInField();
            type(event.target.value);
          }}
          onFocus={stayInField}
          onBlur={() => {
            isWaiting.current = false;
          }}
          onKeyDown={onKeyDown}
          className="ps-8.5"
        />
      </div>
      {/* Always displayed, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="mt-1.5 min-h-4 text-xs text-pretty text-muted-foreground">
        {isSearching ? (
          <span className="animate-in delay-300 fill-mode-both fade-in-0">{t("search.searching")}</span>
        ) : isStillSearching ? (
          t("search.still_searching")
        ) : (
          isIndexing && t("search.indexing")
        )}
        {/* Who sees the results needs no number. Without any, the list says so. */}
        {found !== null && found > 0 && (
          <span className="sr-only"> {hasNext ? t("search.found_many_more") : t("search.found", { count: found })}</span>
        )}
      </p>
    </div>
  );
}
