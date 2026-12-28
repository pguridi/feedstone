import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ErrorCode, FeedInfo, Podcast } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { domainOf, readTyped } from "./address";
import { shortName } from "./name";

/** `search` is that the directory of podcasts did not answer. */
type Failure =
  | { reason: "search" | "not_allowable" | ErrorCode }
  /** The user can allow this address. */
  | { reason: "blocked"; link: string };

type State =
  | { is: "idle" | "adding" | "searching" }
  | { is: "added" | "already_added"; feed: FeedInfo }
  | ({ is: "failed" } & Failure);

const idle: State = { is: "idle" };

/**
 * Adding a feed takes a while, so this lives above the Feeds screen, which people can leave
 * meanwhile. Then a message tells how it ended. `onAdded` makes a form go
 * away that is only there until a feed was added.
 */
export function useAddFeed(onAdded: () => void) {
  const api = useApi();
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [state, setState] = useState<State>(idle);
  /** What the search for a name found. */
  const [podcasts, setPodcasts] = useState<Podcast[] | null>(null);
  /** Whether the form is shown, and is still there after a feed was added. */
  const form = useRef<"stays" | "leaves" | null>(null);
  /** Only the search for the text in the field may show its results. */
  const newestSearch = useRef(0);

  /** For an effect of the form, from which the result can be read. */
  const show = useCallback((how: "stays" | "leaves") => {
    form.current = how;
    return () => {
      form.current = null;
      // Good news is read once. A failure stays, with the address to correct.
      setState((now) => (now.is === "added" || now.is === "already_added" ? idle : now));
    };
  }, []);

  function type(next: string) {
    newestSearch.current++;
    setText(next);
    setPodcasts(null);
    setState(idle);
  }

  const messageOf = (failure: Failure): string => {
    switch (failure.reason) {
      case "blocked": return t("feeds.blocked");
      case "not_allowable": return t("feeds.not_allowable");
      case "search": return t("feeds.podcasts.failed");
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
    const before = state;
    setState({ is: "adding" });
    try {
      const feed = await ask(link);
      if (!feed) return setState(before);
      const is = known?.some(({ id }) => id === feed.id) ? "already_added" : "added";
      setText("");
      setPodcasts(null);
      if (form.current === "leaves") onAdded();
      if (form.current === "stays") {
        setState({ is, feed });
      } else {
        setState(idle);
        toast.success(t(`feeds.${is}`, { title: shortName(feed, t) }));
      }
    } catch (error) {
      const reason = toErrorCode(error);
      const failure = reason === "blocked_address" ? blocked : { reason };
      setState({ is: "failed", ...failure });
      if (form.current === null) {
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
    } catch {
      if (request === newestSearch.current) setState({ is: "failed", reason: "search" });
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
