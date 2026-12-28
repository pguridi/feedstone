import type { TFunction } from "i18next";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ErrorCode, FeedInfo, Replacement } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import type { Messages } from "../home/useUndo";
import { useStable } from "../hooks/useStable";
import { sentences, shorten, shortName } from "./name";
import type { Feeds } from "./useFeeds";

type Work = "retry" | "look" | "replace";

/** What the user asked for one stopped feed, and how it ended. */
export type Attempt = {
  busy: Work | null;
  /** Whether "Try all again" asks. It tells of all together, so a row says nothing. */
  isQuiet: boolean;
  problem: { work: Work; code: ErrorCode } | null;
  /** What its site named. `null` when it names none, and `undefined` before it was asked. */
  found?: Replacement | null;
};

type Outcome<T> =
  | { is: "done"; answer: T }
  | { is: "failed"; code: ErrorCode }
  /** It is no stopped feed any more, or it is being asked already. There is nothing to say about it. */
  | { is: "gone" };

const fresh: Attempt = { busy: null, isQuiet: false, problem: null };

export const stoppedOf = (feeds: FeedInfo[] | null) => (feeds ?? []).filter(({ stopped }) => stopped !== null);
/** Whether its address answers, but maybe for somebody else. Then only the user can go on. */
export const needsDecision = ({ lastError }: FeedInfo) => lastError === "other_feed";
/** Whether another feed is taking its place. It then leaves by itself, so it is not removed. */
export const isLeaving = (attempt?: Attempt) => attempt?.busy === "replace";
/** Those that "Try all again" asks. */
export const retryable = (feeds: FeedInfo[] | null) => stoppedOf(feeds).filter((feed) => !needsDecision(feed));

/**
 * What can be done with the feeds that stopped. A site can take long to answer, and many of them
 * longer, so this lives above the Feeds screen, which people can leave meanwhile. `onStored` loads
 * what shows feeds.
 */
export function useStopped(
  { feeds, load, remove, restore }: Feeds, { offerUndo, fail }: Messages, onStored: () => Promise<unknown>,
) {
  const api = useApi();
  const { t } = useTranslation();
  const [attempts, setAttempts] = useState<Record<string, Attempt>>({});
  /** How far "Try all again" is, while it runs. */
  const [round, setRound] = useState<{ checked: number; total: number; isStopping: boolean } | null>(null);
  const isStopping = useRef(false);
  /** The feeds whose sites are being asked. None is asked twice at a time. */
  const busy = useRef(new Set<string>());
  const canRetry = useStable((id: string) => retryable(feeds).some((feed) => feed.id === id));

  const note = (id: string, change: Partial<Attempt>) =>
    setAttempts((all) => ({ ...all, [id]: { ...fresh, ...all[id], ...change } }));

  /** Without an answer, the feed counts as still there. */
  const isIn = (list: (feeds: FeedInfo[]) => FeedInfo[], id: string) =>
    api.feeds().then((all) => list(all).some((feed) => feed.id === id), () => true);

  /** The list is loaded before the row says how it ended, so that both tell the same. */
  async function run<T>(id: string, work: Work, ask: () => Promise<T>, isQuiet = false): Promise<Outcome<T>> {
    if (busy.current.has(id)) return { is: "gone" };
    busy.current.add(id);
    note(id, { busy: work, isQuiet, problem: null });
    let outcome: Outcome<T>;
    try {
      outcome = { is: "done", answer: await ask() };
    } catch (error) {
      // `not_found` can mean the address, or that the feed became one with another.
      outcome = (await isIn(stoppedOf, id)) ? { is: "failed", code: toErrorCode(error) } : { is: "gone" };
    }
    // A search for a new address stores nothing. A round loads the list when a feed leaves it, and the rest at its end.
    if (isQuiet) {
      if (outcome.is !== "failed") await load();
    } else if (work !== "look" || outcome.is !== "done") await onStored();
    busy.current.delete(id);
    note(id, { busy: null, problem: outcome.is === "failed" && !isQuiet ? { work, code: outcome.code } : null });
    return outcome;
  }

  async function retryAll() {
    if (round) return;
    const ids = retryable(feeds).map(({ id }) => id);
    const total = ids.length;
    const outcomes: Outcome<unknown>[] = [];
    let checked = 0;
    isStopping.current = false;
    setRound({ checked, total, isStopping: false });
    for (const id of ids) {
      if (isStopping.current) break;
      // It may have been removed, or work again.
      if (canRetry(id)) {
        outcomes.push(await run(id, "retry", () => api.retryFeed(id, false), true));
      }
      checked++;
      setRound((now) => now && { ...now, checked });
      // No other answer could be saved either.
      const last = outcomes.at(-1);
      if (last?.is === "failed" && last.code === "storage") break;
    }
    if (outcomes.some(({ is }) => is !== "failed")) void onStored();
    else await load();
    setRound(null);
    const result = resultOf(outcomes, t);
    if (!result) return;
    // Not in the place of an Undo that the user may want.
    toast(sentences(checked < total && t("feeds.stopped.stopped_early", { asked: checked, total }), result));
  }

  return {
    attempts,
    round,
    retryAll,
    /** The one that is being asked still ends. */
    stop: () => {
      isStopping.current = true;
      setRound((now) => now && { ...now, isStopping: true });
    },
    /** `accept` also takes what seems to be another feed. */
    retry: async (feed: FeedInfo, accept: boolean) => {
      const { is } = await run(feed.id, "retry", () => api.retryFeed(feed.id, accept));
      // Nobody wants to hear that of a feed that they removed meanwhile.
      if (is === "done" && (await isIn((all) => all, feed.id))) {
        toast.success(t(accept ? "feeds.stopped.accepted" : "feeds.stopped.works", { title: shortName(feed, t) }));
      }
    },
    look: ({ id }: FeedInfo) => run(id, "look", async () => note(id, { found: await api.findReplacement(id) })),
    replace: async ({ id }: FeedInfo, { title, link }: Replacement) => {
      const outcome = await run(id, "replace", () => api.replaceFeed(id, link));
      if (outcome.is !== "done") return;
      const { feed, wasThere } = outcome.answer;
      offerUndo(t("feeds.stopped.replaced", { title: shorten(title) }), async () => {
        try {
          // It may be gone, also from an Undo that ended halfway.
          if (!wasThere) await api.removeFeed(feed.id).catch((error) => error === "not_found" || Promise.reject(error));
          await api.restoreFeed(id);
        } finally {
          await onStored();
        }
      });
    },
    remove: (feed: FeedInfo) => {
      const removal = remove(feed.id);
      void removal.catch(offerUndo(t("feeds.removed", { title: shortName(feed, t) }), () => removal.then(() => restore(feed.id))));
    },
    removeAll: async () => {
      const ids = stoppedOf(feeds).map(({ id }) => id).filter((id) => !isLeaving(attempts[id]));
      const removals = await Promise.allSettled(ids.map(remove));
      const removed = ids.filter((_, index) => removals[index]!.status === "fulfilled");
      const left = reasonsOf(removals).length;
      if (removed.length === 0) {
        if (left > 0) fail(t("home.not_stored"));
        return;
      }
      const text = sentences(
        t("feeds.stopped.removed", { count: removed.length }), left > 0 && t("feeds.stopped.left", { count: left }),
      );
      offerUndo(text, async () => {
        const [reason] = reasonsOf(await Promise.allSettled(removed.map(restore)));
        if (reason !== undefined) throw reason;
      });
    },
  };
}

/** What is true of all that a round asked. Empty when there is nothing to say. */
function resultOf(outcomes: Outcome<unknown>[], t: TFunction): string {
  const back = outcomes.filter(({ is }) => is === "done").length;
  const codes = outcomes.flatMap((outcome) => (outcome.is === "failed" ? [outcome.code] : []));
  const decide = codes.filter((code) => code === "other_feed").length;
  const isFull = codes.includes("storage");
  // These two say nothing about the feed, so it is not said to fail.
  const isNone = back + decide === 0 && !isFull && codes.some((code) => code !== "refused");
  const isOffline = codes.length > 1 && codes.every((code) => code === "network");
  return sentences(
    back > 0 && t("feeds.stopped.back", { count: back }),
    decide > 0 && t("feeds.stopped.decide", { count: decide }),
    isNone && t(isOffline ? "feeds.stopped.unreachable" : "feeds.stopped.back_none"),
    codes.includes("refused") && t("feeds.stopped.paused"),
    isFull && t("feeds.stopped.failed.storage"),
  );
}

/** Why some failed. One that is not there any more is no failure. */
const reasonsOf = (results: PromiseSettledResult<unknown>[]): unknown[] =>
  results.flatMap((result) => (result.status === "rejected" && result.reason !== "not_found" ? [result.reason] : []));

export type StoppedWork = ReturnType<typeof useStopped>;
