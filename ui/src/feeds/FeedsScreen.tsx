import { StarIcon } from "lucide-react";
import { type MouseEvent, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import type { FeedInfo } from "../api";
import { useApi } from "../api/context";
import type { OfferUndo } from "../home/useHomeCommands";
import { AddFeed } from "./AddFeed";
import { FeedRow } from "./FeedRow";
import { useFeeds } from "./useFeeds";

/** Adds, marks and removes feeds. */
export function FeedsScreen({ offerUndo }: { offerUndo: OfferUndo }) {
  const { t, i18n } = useTranslation();
  const api = useApi();
  const { feeds, failed, load, setImportant, remove } = useFeeds();

  const sorted = useMemo(() => {
    const { compare } = new Intl.Collator(i18n.language);
    return feeds?.toSorted((a, b) => compare(a.title, b.title));
  }, [feeds, i18n.language]);

  async function onRemove(event: MouseEvent<HTMLButtonElement>, { id }: FeedInfo) {
    // The button goes away. The next one takes the focus.
    const row = event.currentTarget.closest("li");
    const next = row?.nextElementSibling ?? row?.previousElementSibling;
    next?.querySelector<HTMLElement>("[data-remove]")?.focus();
    const withdraw = offerUndo(t("feeds.removed"), () => api.restoreFeed(id).then(load));
    await remove(id).catch(withdraw);
  }

  return (
    <ScreenBody title={t("home.views.feeds")}>
      <AddFeed feeds={feeds} onAdded={() => void load()} />
      {failed && <LoadFailed text={t("feeds.load_failed")} onRetry={() => void load()} />}
      {!failed && !sorted && <p role="status" className="text-muted-foreground">{t("feeds.loading")}</p>}
      {sorted && (
        <section aria-labelledby="your-feeds">
          <h2 id="your-feeds" className="text-[15px] font-semibold">{t("feeds.yours")}</h2>
          {sorted.length === 0 ? (
            <p className="mt-2 text-muted-foreground">{t("feeds.none")}</p>
          ) : (
            <>
              <p className="mt-1 text-pretty text-muted-foreground">
                <StarIcon aria-hidden className="me-1.5 inline size-3.5 -translate-y-px" />
                {t("feeds.important_note")}
              </p>
              <ul role="list" className="-mx-3 mt-2">
                {sorted.map((feed) => (
                  <FeedRow
                    key={feed.id}
                    feed={feed}
                    onImportant={() =>
                      void setImportant(feed.id, !feed.important).catch(() => toast.error(t("home.not_stored")))
                    }
                    onRemove={(event) => void onRemove(event, feed)}
                  />
                ))}
              </ul>
            </>
          )}
        </section>
      )}
    </ScreenBody>
  );
}
