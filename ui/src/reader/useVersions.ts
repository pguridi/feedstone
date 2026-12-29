import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { ArticleView, VersionInfo } from "@/api";
import { useApi } from "@/api/context";
import type { OtherText } from "@/home/useSelection";
import { useStableAll } from "@/hooks/useStable";
import { shortcutFor } from "@/keyboard/shortcuts";
import { type Changes, changesIn } from "./changes";
import { holdPlace } from "./keepReading";

/** What stands in the place of the article. */
export type VersionView =
  | { kind: "old"; seenAt: string; article: ArticleView }
  | {
      kind: "comparison";
      from: string;
      to: string;
      /** As it was when the comparison was opened. */
      article: ArticleView;
      changes: Changes | null;
      /** The change that the user is at, from 0. */
      at: number;
    };

/** What an article can do with its versions. */
export type VersionActions = {
  /** Undefined when they could not be loaded. */
  list(): Promise<VersionInfo[] | undefined>;
  open(version: VersionInfo): void;
  /** Compares a version with the shown text. The older one comes first. */
  compare(id: string): void;
  showNewest(): void;
  /** Gives the focus to the reader when what had it is gone. */
  refocus(): void;
};

const scrollTo = (scroller: HTMLElement, top: number) => {
  scroller.scrollTop = top;
};

/**
 * An old version or a comparison over the article in `surface`, and the way back to the same place. `renew`
 * asks for the article again.
 */
export function useVersions(
  articleId: string, article: ArticleView | undefined, surface: RefObject<HTMLElement | null>, edge: () => number, renew: () => void,
  onOtherText?: (other: OtherText | null) => void,
) {
  const api = useApi();
  const [shown, setShown] = useState<{ articleId: string; view: VersionView }>();
  const view = shown?.articleId === articleId ? shown.view : null;
  const setView = (view: VersionView | null) => setShown(view ? { articleId, view } : undefined);
  /** The article with a version that could not be loaded. */
  const [failedIn, setFailedIn] = useState<string>();
  /** The number of the last thing that was asked for. Answers to earlier ones come too late. */
  const asked = useRef(0);
  /** Goes back to where the user was in the article. */
  const goBack = useRef<() => void>(undefined);

  useEffect(() => () => {
    asked.current++;
    goBack.current = undefined;
    setShown(undefined);
    setFailedIn(undefined);
  }, [articleId]);

  /** Whether the focus is on the article, or nowhere. A list or a field beside it keeps the focus. */
  const hasFocus = () => surface.current!.contains(document.activeElement) || document.activeElement!.contains(surface.current);

  const show = (next: VersionView) => {
    const scroller = surface.current!;
    const focused = hasFocus() ? document.activeElement : null;
    if (!goBack.current) {
      const place = scroller.scrollTop;
      const follow = holdPlace(scroller, edge());
      goBack.current = () => {
        scrollTo(scroller, place);
        follow();
        if (focused instanceof HTMLElement && focused.isConnected) focused.focus({ preventScroll: true });
      };
    }
    flushSync(() => setView(next));
    scrollTo(scroller, 0);
    if (focused) scroller.focus({ preventScroll: true });
  };

  const close = () => {
    asked.current++;
    setFailedIn(undefined);
    const takesFocus = hasFocus();
    flushSync(() => setView(null));
    if (takesFocus) surface.current!.focus({ preventScroll: true });
    goBack.current?.();
    goBack.current = undefined;
  };

  /** The answer, or undefined when it failed or when the user went on to something else. */
  const ask = async <T,>(question: Promise<T>): Promise<T | undefined> => {
    const number = ++asked.current;
    setFailedIn(undefined);
    try {
      const answer = await question;
      return number === asked.current ? answer : undefined;
    } catch {
      if (number === asked.current) setFailedIn(articleId);
      return undefined;
    }
  };

  /** Whether there is a change after the current one, or before it. */
  const canStep = (by: 1 | -1) => view?.kind === "comparison" && view.at + by >= 0 && view.at + by < (view.changes?.count ?? 0);

  /** Goes to the change after the current one, or before it. */
  const step = (by: 1 | -1) => {
    if (view?.kind !== "comparison" || !canStep(by)) return;
    const at = view.at + by;
    const scroller = surface.current!;
    const change = scroller.querySelector<HTMLElement>(`[data-change="${at}"]`);
    // As when the comparison cannot be drawn.
    if (!change) return;
    flushSync(() => setView({ ...view, at }));
    change.focus({ preventScroll: true });
    // With what stands above it still in sight.
    scrollTo(scroller, scroller.scrollTop + change.getBoundingClientRect().top - edge() - scroller.clientHeight / 5);
  };

  const actions = useStableAll<VersionActions & { close(): void; step(by: 1 | -1): void }>({
    list: () => ask(api.articleVersions(articleId)),
    open: async ({ id, seenAt }) => {
      if (id === null) return;
      const article = await ask(api.openVersion(articleId, id));
      if (!article) return;
      show({ kind: "old", seenAt, article });
      // It is the last one that was read now, so "See what changed" compares with it.
      renew();
    },
    compare: async (id) => {
      const [from, to] = article!.history.waiting?.id === id ? [null, id] : [id, null];
      const answers = await ask(Promise.all([api.articleVersions(articleId), api.compareVersions(articleId, from, to)]));
      if (!answers) return;
      const [versions, comparison] = answers;
      const timeOf = (id: string | null) => versions.find((version) => version.id === id)?.seenAt ?? "";
      const changes = comparison.type === "lines" ? changesIn(comparison) : null;
      show({ kind: "comparison", from: timeOf(from), to: timeOf(to), article: article!, changes, at: 0 });
    },
    showNewest: () => void ask(api.showNewest(articleId)),
    refocus: () => {
      // Not when the reader itself is gone.
      if (surface.current && hasFocus()) surface.current.focus({ preventScroll: true });
    },
    close,
    step,
  });

  const [canGoOn, canGoBack] = [canStep(1), canStep(-1)];
  const isOpen = view !== null;
  useEffect(() => {
    if (!isOpen) return;
    // On the document, before the keys of the app on the window, which would close the article.
    const onKey = (event: KeyboardEvent) => {
      if (shortcutFor(event) !== "escape") return;
      event.preventDefault();
      actions.close();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [isOpen, actions]);

  // Before it is painted, so that no key comes in between.
  useLayoutEffect(() => {
    if (!isOpen) return;
    onOtherText?.({ canStep: (by) => (by === 1 ? canGoOn : canGoBack), step: actions.step });
    return () => onOtherText?.(null);
  }, [isOpen, canGoOn, canGoBack, actions, onOtherText]);

  return { view, failed: failedIn === articleId, actions };
}
