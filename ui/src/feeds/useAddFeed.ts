import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ErrorCode, FeedInfo } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { domainOf, toLink } from "./address";
import { shortName } from "./name";

type State =
  | { is: "idle" | "adding" }
  | { is: "added" | "already_added"; feed: FeedInfo }
  | { is: "failed"; error: ErrorCode };

const idle: State = { is: "idle" };

/**
 * Adding a feed takes a while, so this lives above the Feeds screen, which people can leave
 * meanwhile. Then a message tells how it ended.
 */
export function useAddFeed() {
  const api = useApi();
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [state, setState] = useState<State>(idle);
  const isShown = useRef(false);

  /** For an effect of the form, from which the result can be read. */
  const show = useCallback(() => {
    isShown.current = true;
    return () => {
      isShown.current = false;
      // Good news is read once. A failure stays, with the address to correct.
      setState((now) => (now.is === "added" || now.is === "already_added" ? idle : now));
    };
  }, []);

  function type(next: string) {
    setText(next);
    setState(idle);
  }

  async function add(known: FeedInfo[] | null) {
    if (state.is === "adding") return;
    const link = toLink(text);
    if (link === null) return setState({ is: "failed", error: "invalid_link" });
    setState({ is: "adding" });
    try {
      const feed = await api.addFeed(link);
      const is = known?.some(({ id }) => id === feed.id) ? "already_added" : "added";
      setText("");
      if (isShown.current) {
        setState({ is, feed });
      } else {
        setState(idle);
        toast.success(t(`feeds.${is}`, { title: shortName(feed, t) }));
      }
    } catch (code) {
      const error = toErrorCode(code);
      setState({ is: "failed", error });
      if (!isShown.current) {
        // Only the domain: the rest of an address can hold a secret.
        toast.error(t("feeds.not_added", { site: domainOf(link) }), {
          description: t(`feeds.adding_errors.${error}`),
        });
      }
    }
  }

  return { text, state, type, add, show };
}

export type AddingFeed = ReturnType<typeof useAddFeed>;
