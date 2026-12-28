import { type RefObject, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "@/components/ui/dialog";
import type { FeedInfo } from "../api";
import { nameOf } from "./name";

/** Asks for the name of a feed. `onRename` gets `null` for the feed's own. */
export function RenameFeed({ feed, onRename, onClose, returnFocus }: {
  feed: FeedInfo;
  onRename: (name: string | null) => void;
  onClose: () => void;
  returnFocus: RefObject<HTMLElement | null>;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [text, setText] = useState(feed.title);

  function rename(name: string | null) {
    if (name === null ? feed.named : name !== feed.title) onRename(name);
    onClose();
  }

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent
        showCloseButton={false}
        className="sm:max-w-md"
        // Without a way back there is nothing to describe.
        {...(!feed.named && { "aria-describedby": undefined })}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          returnFocus.current?.focus();
        }}
      >
        <DialogTitle className="text-[15px]">{t("feeds.rename.title")}</DialogTitle>
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            rename(text.trim() || null);
          }}
        >
          <div>
            <label htmlFor={id} className="font-medium">{t("feeds.rename.name")}</label>
            <input
              id={id}
              type="text"
              dir="auto"
              autoComplete="off"
              value={text}
              aria-describedby={feed.named ? `${id}-own` : undefined}
              onChange={(event) => setText(event.target.value)}
              onFocus={(event) => event.target.select()}
              className="mt-2 h-9 w-full rounded-md border bg-background px-3"
            />
            {feed.named && (
              <DialogDescription id={`${id}-own`} className="mt-2 line-clamp-4 wrap-anywhere">
                {t("feeds.rename.own", { title: nameOf({ ...feed, title: feed.ownTitle }, t) })}
              </DialogDescription>
            )}
          </div>
          <DialogFooter>
            {feed.named && (
              <Button type="button" variant="ghost" size="sm" className="sm:me-auto sm:-ms-3" onClick={() => rename(null)}>
                {t("feeds.rename.use_own")}
              </Button>
            )}
            <Button type="button" variant="outline" size="sm" onClick={onClose}>{t("feeds.rename.cancel")}</Button>
            <Button type="submit" size="sm">{t("feeds.rename.save")}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
