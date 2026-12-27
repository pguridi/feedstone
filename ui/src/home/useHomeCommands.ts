import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useApi } from "../api/context";
import { type Commands, makeCommands } from "../commands/commands";
import type { Screen } from "./screens";
import type { Articles } from "./useArticles";
import type { Selection } from "./useSelection";

/** One message at a time: undo is for the newest change. */
const MESSAGE = "message";

/** Every action of the app, for the keys, the menu and the buttons. */
export function useHomeCommands(
  articles: Articles,
  selection: Selection,
  screen: Screen,
  setScreen: (screen: Screen) => void,
): Commands {
  const api = useApi();
  const { t } = useTranslation();
  const [finished, setFinished] = useState<string[]>([]);
  const [refreshing, setRefreshing] = useState(false);

  const hasList = screen === "home" || screen === "saved";
  const target = hasList ? selection.target : null;
  const isOpen = selection.openId !== null;

  const fail = (text: string) => void toast.error(text, { id: MESSAGE, action: undefined });
  const forget = (id: string) => setFinished((ids) => ids.filter((other) => other !== id));

  async function undo(id: string) {
    forget(id);
    toast.dismiss(MESSAGE);
    const stored = articles.setDone(id, false);
    try {
      await stored;
      selection.select(id);
    } catch {
      setFinished((ids) => [...ids, id]);
      fail(t("home.not_stored"));
    }
  }

  async function markDone(id: string) {
    const next = selection.neighbour(id);
    if (isOpen) selection.close();
    if (next) selection.select(next.id);
    setFinished((ids) => [...ids.filter((other) => other !== id), id]);
    toast(t("home.marked_done"), {
      id: MESSAGE,
      duration: 6000,
      action: { label: t("commands.names.undo"), onClick: () => void undo(id) },
    });
    try {
      await articles.setDone(id, true);
    } catch {
      forget(id);
      selection.select(id);
      fail(t("home.not_stored"));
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

  return makeCommands({
    next: { enabled: hasList && selection.canMove(1), run: () => selection.move(1) },
    previous: { enabled: hasList && selection.canMove(-1), run: () => selection.move(-1) },
    open: { enabled: target !== null, run: () => target && selection.open(target.id) },
    back: { enabled: isOpen, run: selection.close },
    done: { enabled: target !== null, run: () => target && void markDone(target.id) },
    undo: { enabled: finished.length > 0, run: () => void undo(finished.at(-1)!) },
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
}
