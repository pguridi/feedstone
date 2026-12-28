import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Card } from "../api";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import { useUpdates } from "../updates/useUpdates";
import { type Screen, viewOf } from "./screens";
import type { Articles } from "./useArticles";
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
  screen: Screen,
  setScreen: (screen: Screen) => void,
): { commands: Commands; offerUndo: OfferUndo } {
  const api = useApi();
  const { t } = useTranslation();
  const updates = useUpdates();
  const { offerUndo, canUndo, undoLast, fail } = useUndo();
  const [refreshing, setRefreshing] = useState(false);
  /** An undo can run long after it was offered, when another article or list is shown. */
  const latest = useLatest(selection);

  const hasList = viewOf(screen) !== null;
  const target = hasList ? selection.current : null;
  const isOpen = selection.openId !== null;

  async function markDone({ id, title }: Card) {
    const next = selection.leave();
    const undo = () => {
      latest().returnTo(id);
      return articles.setDone(id, false);
    };
    const withdraw = offerUndo(t("home.marked_done"), undo, id, title);
    try {
      await articles.setDone(id, true);
    } catch {
      if (latest().current?.id === next) latest().returnTo(id);
      withdraw();
    }
  }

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
      selection.close();
      setScreen(to);
    },
  });

  const settings = go("settings");
  // The menu of the system has the same command, and Settings shows how it goes.
  const showSettings = useLatest(settings.run);
  useEffect(() => api.onCheckUpdatesChosen(() => showSettings()()), [api, showSettings]);

  const commands = makeCommands({
    next: { enabled: hasList && selection.canMove(1), run: () => selection.move(1) },
    previous: { enabled: hasList && selection.canMove(-1), run: () => selection.move(-1) },
    open: { enabled: target !== null, run: () => target && selection.open(target.id) },
    back: { enabled: isOpen, run: selection.close },
    done: { enabled: target !== null, run: () => target && void markDone(target) },
    undo: { enabled: canUndo, run: undoLast },
    save: {
      enabled: target !== null,
      pressed: target?.saved ?? false,
      run: () => target && articles.setSaved(target.id, !target.saved).catch(() => fail(t("home.not_stored"))),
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
    home: go("home"),
    saved: go("saved"),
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
  return { commands, offerUndo };
}
