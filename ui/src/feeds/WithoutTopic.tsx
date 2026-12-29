import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ScreenBody } from "@/components/ScreenBody";
import { Button } from "@/components/ui/button";
import { folderIds } from "../folders/nodes";
import { Tree, type TreeSource } from "../folders/Tree";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";
import { details } from "./details";

/** The Feeds screen with only the feeds that have no topic, to give them one. */
export function WithoutTopic({ tree, without, onShowAll }: {
  tree: TreeSource;
  /** Their IDs. It stays the same between renders. */
  without: ReadonlySet<string>;
  onShowAll: () => void;
}) {
  const { t } = useTranslation();
  /** For this visit only: a closed folder would hide what somebody came for. */
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
  const button = useRef<HTMLButtonElement>(null);
  const isEmpty = !tree.feeds.feeds?.some(({ id }) => without.has(id));

  // The last one got a topic, and had the focus.
  useLayoutEffect(() => {
    if (isEmpty && document.activeElement === document.body) button.current!.focus();
  }, [isEmpty]);

  const folders = {
    ...tree.folders,
    closed,
    setOpen: (id: string, isOpen: boolean) => setClosed(new Set(isOpen ? [...closed].filter((other) => other !== id) : [...closed, id])),
    setAllOpen: (isOpen: boolean) => setClosed(new Set(isOpen ? [] : folderIds(tree.folders.tree ?? []))),
  };
  return (
    <ScreenBody title={t("home.views.feeds")}>
      <section aria-labelledby="without-topic">
        <h2 id="without-topic" className="text-[0.9375rem] font-semibold">{t("feeds.without.title")}</h2>
        <p role="status" className="mt-1 text-pretty text-muted-foreground">{t(isEmpty ? "feeds.without.none" : "feeds.without.text")}</p>
        <Button ref={button} size="sm" variant="outline" wraps className="mt-3" onClick={onShowAll} onKeyDown={ignoreHeldKey}>
          {t("feeds.without.show_all")}
        </Button>
        <div className="-mx-3 mt-3">
          <Tree source={{ ...tree, folders }} only={without} details={details} aria-labelledby="without-topic" />
        </div>
      </section>
    </ScreenBody>
  );
}
