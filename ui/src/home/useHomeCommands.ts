import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import { type Screen, viewOf } from "./screens";
import type { Articles } from "./useArticles";
import type { Selection } from "./useSelection";

type Undoable = { key: unknown; undo: () => Promise<unknown>; isWithdrawn?: boolean };

/**
 * Says what was done, and lets the message, the key and the menu undo it. A second offer with the
 * same key takes the place of the first. Call the returned function when the change was not
 * stored: it withdraws the offer and says so.
 */
export type OfferUndo = (text: string, undo: () => Promise<unknown>, key?: unknown) => () => void;

/** Every action of the app, for the keys, the menu and the buttons. */
export function useHomeCommands(
  articles: Articles,
  selection: Selection,
  screen: Screen,
  setScreen: (screen: Screen) => void,
): { commands: Commands; offerUndo: OfferUndo } {
  const api = useApi();
  const { t } = useTranslation();
  const [finished, setFinished] = useState<Undoable[]>([]);
  const [refreshing, setRefreshing] = useState(false);
  /** An undo can run long after it was offered, when another list is shown. */
  const latest = useRef({ articles, selection });
  useEffect(() => {
    latest.current = { articles, selection };
  });

  const hasList = viewOf(screen) !== null;
  const target = hasList ? selection.current : null;
  const isOpen = selection.openId !== null;

  /**
   * One message at a time: undo is for the newest change. Each is a new one, because a message
   * that is leaving cannot come back.
   */
  const message = useRef<string | number>(undefined);
  const clear = () => {
    if (message.current !== undefined) toast.dismiss(message.current);
  };
  const fail = (text: string) => {
    clear();
    message.current = toast.error(text);
  };
  const forget = (key: unknown) => setFinished((all) => all.filter((other) => other.key !== key));
  const remember = (action: Undoable) =>
    setFinished((all) => [...all.filter(({ key }) => key !== action.key), action]);

  async function run(action: Undoable) {
    forget(action.key);
    clear();
    try {
      await action.undo();
    } catch {
      if (!action.isWithdrawn) remember(action);
      fail(t("home.not_stored"));
    }
  }

  const offerUndo: OfferUndo = (text, undo, key = undo) => {
    const action: Undoable = { key, undo };
    remember(action);
    clear();
    message.current = toast(text, {
      duration: 6000,
      action: { label: t("commands.names.undo"), onClick: () => void run(action) },
    });
    return () => {
      action.isWithdrawn = true;
      forget(key);
      fail(t("home.not_stored"));
    };
  };

  async function markDone(id: string) {
    const next = selection.leave();
    const undo = () => {
      latest.current.selection.returnTo(id);
      return latest.current.articles.setDone(id, false);
    };
    const withdraw = offerUndo(t("home.marked_done"), undo, id);
    try {
      await articles.setDone(id, true);
    } catch {
      if (latest.current.selection.current?.id === next) latest.current.selection.returnTo(id);
      withdraw();
    }
  }

  async function refresh() {
    setRefreshing(true);
    try {
      await api.refresh();
      await latest.current.articles.reload();
    } catch {
      fail(t("home.refresh_failed"));
    } finally {
      setRefreshing(false);
    }
  }

  const go = (to: Screen) => ({
    run: () => {
      if (isOpen) selection.close();
      // A list has the focus on its current article, also when the sidebar was used to get there.
      selection.focusList();
      setScreen(to);
    },
  });

  const commands = makeCommands({
    next: { enabled: hasList && selection.canMove(1), run: () => selection.move(1) },
    previous: { enabled: hasList && selection.canMove(-1), run: () => selection.move(-1) },
    open: { enabled: target !== null, run: () => target && selection.open(target.id) },
    back: { enabled: isOpen, run: selection.close },
    done: { enabled: target !== null, run: () => target && void markDone(target.id) },
    undo: { enabled: finished.length > 0, run: () => void run(finished.at(-1)!) },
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
    settings: go("settings"),
  });
  return { commands, offerUndo };
}
