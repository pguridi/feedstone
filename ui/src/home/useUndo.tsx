import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

type Undoable = { key: unknown; undo: () => Promise<unknown>; isWithdrawn?: boolean };

/**
 * Says what was done, and lets the message, the key and the menu undo it. A second offer with the
 * same key takes the place of the first. `title` names the article. Call the returned function
 * when the change was not stored: it withdraws the offer and says so.
 */
export type OfferUndo = (text: string, undo: () => Promise<unknown>, key?: unknown, title?: string) => () => void;

/** The changes that can be undone, and the one message that is on the screen. */
export function useUndo() {
  const { t } = useTranslation();
  const [finished, setFinished] = useState<Undoable[]>([]);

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
  const tell = (text: string) => {
    clear();
    message.current = toast(text);
  };
  const forget = (key: unknown) => setFinished((all) => all.filter((other) => other.key !== key));
  const remember = (action: Undoable) =>
    setFinished((all) => [...all.filter(({ key }) => key !== action.key), action]);

  async function run(action: Undoable) {
    forget(action.key);
    clear();
    try {
      await action.undo();
    } catch (error) {
      // Trying again would never help, and would keep the older ones out of reach.
      const isLost = error === "not_found";
      if (!isLost && !action.isWithdrawn) remember(action);
      fail(t(isLost ? "home.undo_lost" : "home.not_stored"));
    }
  }

  const offerUndo: OfferUndo = (text, undo, key = undo, title) => {
    const action: Undoable = { key, undo };
    remember(action);
    clear();
    message.current = toast(text, {
      description: title && <span dir="auto" className="block truncate">{title}</span>,
      duration: 6000,
      action: { label: t("commands.names.undo"), onClick: () => void run(action) },
    });
    return () => {
      action.isWithdrawn = true;
      forget(key);
      fail(t("home.not_stored"));
    };
  };

  return {
    offerUndo,
    canUndo: finished.length > 0,
    undoLast: () => void run(finished.at(-1)!),
    /** Shows that something failed, in the place of the last message. */
    fail,
    /** Says something that needs no undo, in the same place. */
    tell,
  };
}

/** What other work can say in that one message. */
export type Messages = Pick<ReturnType<typeof useUndo>, "offerUndo" | "fail">;
