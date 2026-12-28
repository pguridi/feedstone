import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ErrorCode, FeedInfo, Podcast } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { useShown } from "../hooks/useShown";
import { domainOf, readTyped } from "./address";
import { shortName } from "./name";

type Failure =
  | { reason: "not_allowable" | ErrorCode }
  /** The search for podcasts failed. */
  | { reason: "search"; code: ErrorCode }
  /** The user can allow this address, though not right after a refusal. */
  | { reason: "blocked"; link: string; isTooSoon?: boolean };

type State =
  | { is: "idle" | "adding" | "searching" }
  | { is: "added" | "already_added"; feed: FeedInfo }
  | ({ is: "failed" } & Failure);

const idle: State = { is: "idle" };

/**
 * Adding a feed takes a while, so this lives above the Feeds screen, which people can leave
 * meanwhile. Then a message tells how it ended. `onAdded` loads again what a new feed changes.
 */
export function useAddFeed(onAdded: () => void) {
  const api = useApi();
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [state, setState] = useState<State>(idle);
  /** What the search for a name found. */
  const [podcasts, setPodcasts] = useState<Podcast[] | null>(null);
  /** Only the search for the text in the field may show its results. */
  const newestSearch = useRef(0);

  // Good news is read once. A failure stays, with the address to correct.
  const { show, shown } = useShown(() =>
    setState((now) => (now.is === "added" || now.is === "already_added" ? idle : now)));

  function type(next: string) {
    newestSearch.current++;
    setText(next);
    setPodcasts(null);
    setState(idle);
  }

  const messageOf = (failure: Failure): string => {
    switch (failure.reason) {
      case "blocked": return t(failure.isTooSoon ? "feeds.adding_errors.too_soon" : "feeds.blocked");
      case "not_allowable": return t("feeds.not_allowable");
      case "search": {
        const { code } = failure;
        // Whatever else its directory answered is nothing that the user can change.
        return t(`feeds.podcasts.errors.${code === "network" || code === "timeout" ? code : "server"}`);
      }
      default: return t(`feeds.adding_errors.${failure.reason}`);
    }
  };

  /** `ask` gives `null` when the user refused. `blocked` is what to say of an address on the own network. */
  async function subscribe(
    link: string,
    known: FeedInfo[] | null,
    ask: (link: string) => Promise<FeedInfo | null>,
    blocked: Failure,
  ) {
    if (state.is === "adding") return;
    setState({ is: "adding" });
    try {
      const feed = await ask(link);
      if (!feed) return setState({ is: "failed", reason: "blocked", link });
      const is = known?.some(({ id }) => id === feed.id) ? "already_added" : "added";
      setText("");
      setPodcasts(null);
      onAdded();
      if (shown() === "stays") {
        setState({ is, feed });
      } else {
        setState(idle);
        toast.success(t(`feeds.${is}`, { title: shortName(feed, t) }));
      }
    } catch (error) {
      const reason = toErrorCode(error);
      const failure: Failure =
        reason === "blocked_address" ? blocked
        : reason === "too_soon" ? { reason: "blocked", link, isTooSoon: true }
        : { reason };
      setState({ is: "failed", ...failure });
      if (shown() === null) {
        // Only the domain: the rest of an address can hold a secret.
        toast.error(t("feeds.not_added", { site: domainOf(link) }), { description: messageOf(failure) });
      }
    }
  }

  async function search(name: string) {
    if (state.is === "searching") return;
    const request = ++newestSearch.current;
    setPodcasts(null);
    setState({ is: "searching" });
    try {
      const found = await api.findPodcasts(name);
      if (request !== newestSearch.current) return;
      setPodcasts(found);
      setState(idle);
    } catch (error) {
      if (request === newestSearch.current) setState({ is: "failed", reason: "search", code: toErrorCode(error) });
    }
  }

  return {
    text,
    state,
    podcasts,
    /** Why it failed, when it did. */
    failure: state.is === "failed" ? messageOf(state) : null,
    type,
    show,
    /** Adds the address in the field, or searches for the podcast with that name. */
    submit: async (known: FeedInfo[] | null) => {
      if (state.is === "adding") return;
      const typed = readTyped(text);
      if (typed.is === "link") return subscribe(typed.link, known, api.addFeed, { reason: "blocked", link: typed.link });
      if (typed.is === "name") return search(typed.name);
      setState({ is: "failed", reason: "invalid_link" });
    },
    addPodcast: ({ link }: Podcast, known: FeedInfo[] | null) =>
      // Its address comes from the directory, so the user is not asked to allow a private one.
      subscribe(link, known, api.addFeed, { reason: "blocked_address" }),
    /** Asks in a dialog of the system. */
    allow: async (known: FeedInfo[] | null) => {
      if (state.is !== "failed" || state.reason !== "blocked") return;
      // Only the address that was pasted can be allowed. Blocked again means that it leads to another.
      return subscribe(state.link, known, api.allowPrivateFeed, { reason: "not_allowable" });
    },
  };
}

export type AddingFeed = ReturnType<typeof useAddFeed>;
