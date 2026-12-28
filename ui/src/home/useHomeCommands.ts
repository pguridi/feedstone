import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { Card, ListId } from "../api";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import { useUpdates } from "../updates/useUpdates";
import { type OpenList, type Screen, viewOf } from "./screens";
import { type Articles, keyOf } from "./useArticles";
import { useStable } from "./useStable";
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
): { commands: Commands; offerUndo: OfferUndo; markAllDone: (list: ListId) => Promise<void> } {
  const api = useApi();
  const { t, i18n } = useTranslation();
  const updates = useUpdates();
  const { offerUndo, canUndo, undoLast, fail } = useUndo();
  const [refreshing, setRefreshing] = useState(false);
  /** The lists that are being marked as done. */
  const [marking, setMarking] = useState<string[]>([]);
  /** An undo can run long after it was offered, when another article or list is shown. */
  const latest = useLatest(selection);

  const view = viewOf(screen);
  const hasList = view !== null;
  /** The folder or feed whose list is shown. */
  const openList = typeof view === "object" ? view : null;
  const target = hasList ? selection.current : null;
  const isOpen = selection.openId !== null;

  async function markDone(card: Card) {
    const { id, title } = card;
    const next = selection.leave();
    const undo = () => {
      latest().returnTo(id);
      return articles.setDone(card, false);
    };
    const withdraw = offerUndo(t("home.marked_done"), undo, id, title);
    try {
      await articles.setDone(card, true);
    } catch {
      if (latest().current?.id === next) latest().returnTo(id);
      withdraw();
    }
  }

  /** For any list, also one that is not shown. */
  const markAllDone = useStable(async (list: ListId) => {
    const key = keyOf(list);
    if (marking.includes(key)) return;
    if (openList && keyOf(openList) === key) selection.close();
    setMarking((all) => [...all, key]);
    try {
      const { at, count } = await api.doneAll(list);
      if (count === 0) return void toast(t("home.all_done_none"));
      const number = new Intl.NumberFormat(i18n.language).format(count);
      offerUndo(t("home.all_done", { count, number }), () => api.undoDoneAll(at).then(articles.reload));
      await articles.reload();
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
      await articles.reload();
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
    open: { enabled: target !== null, run: () => target && selection.open(target.id) },
    back: {
      enabled: isOpen || openList !== null || view === "search",
      run: () => {
        if (isOpen) selection.close();
        else if (openList) home.run();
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
      run: () => target && articles.setSaved(target, !target.saved).catch(() => fail(t("home.not_stored"))),
    },
    original: {
      enabled: target !== null,
      run: () => target && api.openOriginal(target.id).catch(() => fail(t("home.original_failed"))),
    },
    show_more: {
      enabled: screen === "home" && articles.canShowMore,
      run: () => articles.showMore().catch(() => fail(t("home.more_failed"))),
    },
    refresh: { enabled: !refreshing, run: () => void refresh() },
    home,
    saved: go("saved"),
    search: go("search"),
    feeds: go("feeds"),
    settings,
    check_updates: {
      enabled: updates.info !== undefined && updates.info.channel !== "local",
      run: () => {
        settings.run();
        updates.check();
      },
    },
  });
  return { commands, offerUndo, markAllDone };
}
