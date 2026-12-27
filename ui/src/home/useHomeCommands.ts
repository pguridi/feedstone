import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import { type Screen, viewOf } from "./screens";
import type { Articles } from "./useArticles";
import type { Selection } from "./useSelection";

/** One message at a time: undo is for the newest change. */
const MESSAGE = "message";

type Undoable = { key: unknown; undo: () => Promise<unknown> };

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
  const target = hasList ? selection.target : null;
  const isOpen = selection.openId !== null;

  const fail = (text: string) => void toast.error(text, { id: MESSAGE, action: undefined });
  const forget = (key: unknown) => setFinished((all) => all.filter((other) => other.key !== key));
  const remember = (action: Undoable) =>
    setFinished((all) => [...all.filter(({ key }) => key !== action.key), action]);

  async function run(action: Undoable) {
    forget(action.key);
    toast.dismiss(MESSAGE);
    try {
      await action.undo();
    } catch {
      remember(action);
      fail(t("home.not_stored"));
    }
  }

  const offerUndo: OfferUndo = (text, undo, key = undo) => {
    const action = { key, undo };
    remember(action);
    toast(text, {
      id: MESSAGE,
      duration: 6000,
      action: { label: t("commands.names.undo"), onClick: () => void run(action) },
    });
    return () => {
      forget(key);
      fail(t("home.not_stored"));
    };
  };

  async function markDone(id: string) {
    const next = selection.neighbour(id);
    if (isOpen) selection.close();
    if (next) selection.select(next.id);
    const undo = async () => {
      await latest.current.articles.setDone(id, false);
      latest.current.selection.select(id);
    };
    const withdraw = offerUndo(t("home.marked_done"), undo, id);
    try {
      await articles.setDone(id, true);
    } catch {
      selection.select(id);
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
      if (isOpen) selection.close();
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
    show_more: { enabled: screen === "home" && articles.canShowMore, run: () => void articles.showMore() },
    refresh: { enabled: !refreshing, run: () => void refresh() },
    home: go("home"),
    saved: go("saved"),
    feeds: go("feeds"),
    settings: go("settings"),
  });
  return { commands, offerUndo };
}
