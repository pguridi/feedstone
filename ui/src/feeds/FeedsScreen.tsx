import { FolderPlusIcon, StarIcon } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import { Button } from "@/components/ui/button";
import type { FeedInfo } from "../api";
import { NewFolder } from "../folders/NewFolder";
import { Tree, type TreeSource } from "../folders/Tree";
import { useUnread } from "../home/useUnread";
import { FirstRun } from "../starter/FirstRun";
import type { Starting } from "../starter/useStart";
import { AddFeed } from "./AddFeed";
import { CheckProgress } from "./CheckProgress";
import { FeedDetails } from "./FeedDetails";
import { MoveFeeds } from "./MoveFeeds";
import { StoppedFeeds } from "./StoppedFeeds";
import type { AddingFeed } from "./useAddFeed";
import type { MovingFeeds } from "./useMoveFeeds";
import type { StoppedWork } from "./useStopped";

const details = (feed: FeedInfo) => <FeedDetails feed={feed} />;

/** Adds feeds, shows how each one does, and changes or removes them. The tree is that of the sidebar. */
export function FeedsScreen({ tree, adding, moving, starting, stopped, checkTotal }: {
  tree: TreeSource;
  adding: AddingFeed;
  moving: MovingFeeds;
  starting: Starting;
  stopped: StoppedWork;
  /** The number that `CheckProgress` counts to. */
  checkTotal: number;
}) {
  const { t } = useTranslation();
  const unread = useUnread();
  const field = useRef<HTMLInputElement>(null);
  const newFolder = useRef<HTMLButtonElement>(null);
  const yours = useRef<HTMLHeadingElement>(null);
  const [isNaming, setNaming] = useState(false);
  const { feeds, failed, load } = tree.feeds;
  const { folders } = tree;
  const isLoading = !failed && (!feeds || (!folders.tree && !folders.failed));
  const isEmpty = feeds?.length === 0;

  // The last feed went away with what had the focus.
  const wasEmpty = useRef(isEmpty);
  useLayoutEffect(() => {
    if (isEmpty && wasEmpty.current === false && document.activeElement === document.body) field.current?.focus();
    wasEmpty.current = isEmpty;
  }, [isEmpty]);

  return (
    <ScreenBody title={t("home.views.feeds")}>
      <AddFeed feeds={feeds} adding={adding} field={field} />
      {failed && <LoadFailed text={t("feeds.load_failed")} onRetry={load} />}
      {isLoading && <p role="status" className="text-muted-foreground">{t("feeds.loading")}</p>}
      {unread && <CheckProgress unchecked={unread.unchecked} total={checkTotal} />}
      {isEmpty && <FirstRun starting={starting} />}
      {!isLoading && feeds && <StoppedFeeds feeds={feeds} work={stopped} onLeave={() => yours.current?.focus()} />}
      {!isLoading && feeds && !isEmpty && (
        <section aria-labelledby="your-feeds">
          <div className="flex items-center justify-between gap-4">
            <h2 ref={yours} id="your-feeds" tabIndex={-1} className="text-[0.9375rem] font-semibold">{t("feeds.yours")}</h2>
            <Button ref={newFolder} size="sm" variant="outline" onClick={() => setNaming(true)}>
              <FolderPlusIcon />
              {t("folders.new")}
            </Button>
          </div>
          <p className="mt-1 text-pretty text-muted-foreground">
            <StarIcon aria-hidden className="me-1.5 inline size-3.5 -translate-y-px" />
            {t("feeds.important_note")}
          </p>
          <div className="-mx-3 mt-2">
            <Tree source={tree} details={details} aria-labelledby="your-feeds" />
          </div>
        </section>
      )}
      {isNaming && (
        <NewFolder
          source={tree}
          parent={null}
          onClose={() => setNaming(false)}
          returnFocus={() => newFolder.current?.focus({ preventScroll: true })}
        />
      )}
      <MoveFeeds moving={moving} hasFeeds={Boolean(feeds?.length)} />
    </ScreenBody>
  );
}
