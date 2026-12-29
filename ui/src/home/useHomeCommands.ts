import { useCallback, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import type { Card, ListId } from "../api";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import { BACK, FORWARD } from "../player/mediaSession";
import type { Player } from "../player/player";
import { TOPICS_TITLE } from "../topics/TopicSettings";
import { useUpdates } from "../updates/useUpdates";
import { articleName } from "./name";
import { type OpenList, type Screen, viewOf } from "./screens";
import { type Articles, keyOf } from "./useArticles";
import { useStable } from "../hooks/useStable";
import type { Selection } from "./useSelection";
import { type OfferUndo, useUndo } from "./useUndo";

/** Gives the value of the newest render, for work that ends long after its own. */
function useLatest<T>(value: T): () => T {
  const latest = useRef(value);
  useEffect(() => {
    latest.current = value;
  });
  return useCallback(() => latest.current, []);
}

/** Every action of the app, for the keys, the menu and the buttons. */
export function useHomeCommands(
  articles: Articles,
  selection: Selection,
  screen: Screen | OpenList,
  setScreen: (screen: Screen) => void,
  /** Loads again everything that a change of many articles shows in. Never rejects. */
  reload: (options?: { isStale: boolean }) => Promise<unknown>,
  /** Null while there is nothing in its bar. */
  player: Player | null,
): {
  commands: Commands;
  offerUndo: OfferUndo;
  fail: (text: string) => void;
  /** Says when a change was not stored. */
  orSay: (stored: Promise<unknown>) => void;
  markAllDone: (list: ListId) => Promise<void>;
  openOriginal: (articleId: string) => void;
} {
  const api = useApi();
  const { t } = useTranslation();
  const updates = useUpdates();
  const { offerUndo, canUndo, undoLast, fail, tell } = useUndo();
  const orSay = (stored: Promise<unknown>) => void stored.catch(() => fail(t("home.not_stored")));
  const openOriginal = (articleId: string) =>
    void api.openOriginal(articleId).catch(() => fail(t("home.original_failed")));
  const [refreshing, setRefreshing] = useState(false);
  /** The lists that are being marked as done. */
  const [marking, setMarking] = useState<string[]>([]);
  /** An undo can run long after it was offered, when another article or list is shown. */
  const latest = useLatest(selection);

  const view = viewOf(screen);
  const hasList = view !== null;
  /** The folder or feed whose list is shown. */
  const openList = typeof view === "object" ? view : null;
  /** Going back from it leads to Home. */
  const isBelowHome = openList !== null || screen === "discover";
  /** The current article, also while the reader shows another text in its place. */
  const highlighted = hasList ? selection.current : null;
  /** What a command may act on: nothing happens to an article that the user does not see. */
  const target = selection.otherText ? null : highlighted;
  const isOpen = selection.openId !== null;

  async function markDone(card: Card) {
    const { id, title } = card;
    const next = selection.leave();
    const undo = () => {
      latest().returnTo(id);
      return articles.setDone(card, false);
    };
    const withdraw = offerUndo(t("home.marked_done"), undo, id, articleName(title, t));
    try {
      await articles.setDone(card, true);
    } catch {
      if (latest().current?.id === next) latest().returnTo(id);
      withdraw();
    }
  }

  /** For any list. What came into the list on the screen after it was loaded stays. */
  const markAllDone = useStable(async (list: ListId) => {
    const key = keyOf(list);
    if (marking.includes(key)) return;
    const isShown = openList !== null && keyOf(openList) === key;
    if (isShown) selection.close();
    setMarking((all) => [...all, key]);
    try {
      let moment = null;
      if (isShown) {
        const list = await articles.momentOfList();
        // Otherwise what the user never saw would be marked too.
        if (list.moment === null) return fail(t("home.not_stored"));
        if (list.isNew) return tell(t("home.all_done_look"));
        moment = list.moment;
      }
      const { at, count } = await api.doneAll(list, moment);
      if (count === 0) tell(t("home.all_done_none"));
      else offerUndo(t("home.all_done", { count }), () => api.undoDoneAll(at).then(() => reload({ isStale: true })));
      await reload({ isStale: true });
    } catch {
      fail(t("home.not_stored"));
    } finally {
      setMarking((all) => all.filter((other) => other !== key));
    }
  });

  async function refresh() {
    setRefreshing(true);
    try {
      await api.refresh();
      await reload();
    } catch {
      fail(t("home.refresh_failed"));
    } finally {
      setRefreshing(false);
    }
  }

  const go = (to: Screen) => ({
    run: () => {
      // It also gives the focus to the list, when the sidebar was used to get there.
      selection.close(to === "search" ? "field" : "list");
      setScreen(to);
    },
  });

  const home = go("home");
  const settings = go("settings");
  // The menu of the system has the same command, and Settings shows how it goes.
  const showSettings = useLatest(settings.run);
  useEffect(() => api.onCheckUpdatesChosen(() => showSettings()()), [api, showSettings]);

  const commands = makeCommands({
    next: { enabled: hasList && selection.canMove(1), run: () => selection.move(1) },
    previous: { enabled: hasList && selection.canMove(-1), run: () => selection.move(-1) },
    open: { enabled: highlighted !== null, run: () => highlighted && selection.open(highlighted.id) },
    back: {
      enabled: isOpen || isBelowHome || view === "search",
      run: () => {
        if (isOpen) selection.close();
        else if (isBelowHome) home.run();
        else selection.close("field");
      },
    },
    done: { enabled: target !== null, run: () => target && void markDone(target) },
    done_all: {
      enabled: openList !== null && !marking.includes(keyOf(openList)) && (selection.current !== null || articles.hasNext),
      run: () => openList && void markAllDone(openList),
    },
    undo: { enabled: canUndo, run: undoLast },
    save: {
      enabled: target !== null,
      pressed: target?.saved ?? false,
      run: () => target && orSay(articles.setSaved(target, !target.saved)),
    },
    original: {
      enabled: target !== null,
      run: () => target && openOriginal(target.id),
    },
    next_change: { enabled: selection.otherText?.canGoOn ?? false, run: () => selection.otherText?.step(1) },
    previous_change: { enabled: selection.otherText?.canGoBack ?? false, run: () => selection.otherText?.step(-1) },
    show_more: {
      enabled: screen === "home" && articles.canShowMore,
      run: () => articles.showMore().catch(() => fail(t("home.more_failed"))),
    },
    refresh: { enabled: !refreshing, run: () => void refresh() },
    play_pause: { enabled: player !== null, run: () => player?.toggle() },
    skip_back: { enabled: player !== null, run: () => player?.skip(-BACK) },
    skip_forward: { enabled: player !== null, run: () => player?.skip(FORWARD) },
    home,
    saved: go("saved"),
    search: go("search"),
    discover: go("discover"),
    feeds: go("feeds"),
    settings,
    topics: {
      run: () => {
        flushSync(settings.run);
        document.getElementById(TOPICS_TITLE)!.focus();
      },
    },
    check_updates: {
      enabled: updates.info !== undefined && updates.info.channel !== "local",
      run: () => {
        settings.run();
        updates.check();
      },
    },
  });
  return { commands, offerUndo, fail, orSay, markAllDone, openOriginal };
}
