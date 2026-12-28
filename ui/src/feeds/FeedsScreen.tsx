import { StarIcon } from "lucide-react";
import { type MouseEvent, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import type { FeedInfo, ListId } from "../api";
import { useApi } from "../api/context";
import { useStable } from "../home/useStable";
import type { OfferUndo } from "../home/useUndo";
import { useUnread } from "../home/useUnread";
import { FirstRun } from "../starter/FirstRun";
import { AddFeed } from "./AddFeed";
import { CheckProgress } from "./CheckProgress";
import { FeedRow } from "./FeedRow";
import { MoveFeeds } from "./MoveFeeds";
import { nameOf, shortName } from "./name";
import type { AddingFeed } from "./useAddFeed";
import { type FeedChange, useFeeds } from "./useFeeds";

/** Adds feeds, shows how each one does, and changes or removes them. */
export function FeedsScreen({ adding, checkTotal, offerUndo, onDoneAll, onStarted }: {
  adding: AddingFeed;
  /** The number that `CheckProgress` counts to. */
  checkTotal: number;
  offerUndo: OfferUndo;
  /** It must stay the same between renders. */
  onDoneAll: (list: ListId) => void;
  /** The first feeds were chosen, and their articles are on their way. */
  onStarted: () => void;
}) {
  const { t, i18n } = useTranslation();
  const api = useApi();
  const { feeds, failed, load, change, remove } = useFeeds();
  const unread = useUnread();
  const field = useRef<HTMLInputElement>(null);

  const hasAdded = adding.state.is === "added";
  useEffect(() => {
    if (hasAdded) void load();
  }, [hasAdded, load]);

  const sorted = useMemo(() => {
    const { compare } = new Intl.Collator(i18n.language);
    return feeds?.toSorted((a, b) => compare(nameOf(a, t), nameOf(b, t)));
  }, [feeds, i18n.language, t]);

  const onChange = useStable((id: string, values: FeedChange) =>
    void change(id, values).catch(() => toast.error(t("home.not_stored"))));
  const onRemove = useStable((event: MouseEvent<HTMLButtonElement>, feed: FeedInfo) => {
    // The button goes away. The next one takes the focus, or the field when there is none.
    const row = event.currentTarget.closest("li");
    const next = row?.nextElementSibling ?? row?.previousElementSibling;
    (next?.querySelector<HTMLElement>("[data-remove]") ?? field.current)?.focus();
    const removal = remove(feed.id);
    const undo = () => removal.then(() => api.restoreFeed(feed.id)).then(load);
    removal.catch(offerUndo(t("feeds.removed", { title: shortName(feed, t) }), undo));
  });

  return (
    <ScreenBody title={t("home.views.feeds")}>
      <AddFeed feeds={feeds} adding={adding} field={field} />
      {failed && <LoadFailed text={t("feeds.load_failed")} onRetry={load} />}
      {!failed && !sorted && <p role="status" className="text-muted-foreground">{t("feeds.loading")}</p>}
      {unread && <CheckProgress unchecked={unread.unchecked} total={checkTotal} />}
      {sorted?.length === 0 && <FirstRun onStarted={onStarted} />}
      {sorted && sorted.length > 0 && (
        <section aria-labelledby="your-feeds">
          <h2 id="your-feeds" className="text-[15px] font-semibold">{t("feeds.yours")}</h2>
          <p className="mt-1 text-pretty text-muted-foreground">
            <StarIcon aria-hidden className="me-1.5 inline size-3.5 -translate-y-px" />
            {t("feeds.important_note")}
          </p>
          <ul role="list" className="-mx-3 mt-2">
            {sorted.map((feed) => (
              <FeedRow
                key={feed.id}
                feed={feed}
                unread={unread?.feeds[feed.id] ?? 0}
                onChange={onChange}
                onRemove={onRemove}
                onDoneAll={onDoneAll}
              />
            ))}
          </ul>
        </section>
      )}
      <MoveFeeds hasFeeds={Boolean(sorted?.length)} />
    </ScreenBody>
  );
}
