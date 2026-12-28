import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import type { ErrorCode, LookEntry } from "../api";
import { useApi } from "../api/context";
import { toErrorCode } from "../api/errors";
import { articleName } from "../home/name";
import { timeAgo } from "../home/time";

type State = { is: "new" | "asking" } | { is: "failed"; error: ErrorCode } | { is: "there"; entries: LookEntry[]; at: number };

/** The latest articles of a feed that is not followed. Its site is asked when they are opened, and once is enough. */
export function useLook(id: string) {
  const api = useApi();
  const [isOpen, setOpen] = useState(false);
  const [state, setState] = useState<State>({ is: "new" });

  /** The request on its way. The site gets no second one meanwhile. */
  const running = useRef<Promise<void> | null>(null);

  /** A failure stays until the new answer is there, because its button has the focus. */
  const ask = () =>
    (running.current ??= api.lookAtCatalogue(id)
      .then(
        (entries) => setState({ is: "there", entries, at: Date.now() }),
        (error: unknown) => setState({ is: "failed", error: toErrorCode(error) }),
      )
      .finally(() => {
        running.current = null;
      }));
  return {
    isOpen,
    state,
    ask,
    toggle: () => {
      setOpen(!isOpen);
      if (isOpen || state.is === "asking" || state.is === "there") return;
      setState({ is: "asking" });
      void ask();
    },
  };
}

/** Which text says why a look failed. It blames the site only for what the site did. */
function reasonOf(error: ErrorCode) {
  switch (error) {
    case "network": case "timeout": case "refused": case "server": case "blocked_address": return error;
    case "storage": case "too_new": case "unknown": return "own";
    default: return "unexpected";
  }
}

/** What the site answered, below the row of its feed. */
export function Look({ id, host, state, onRetry }: {
  id: string;
  host: string;
  state: State;
  onRetry: () => Promise<void>;
}) {
  const { t, i18n } = useTranslation();
  const answer = state.is === "there" ? state : null;
  const hasEntries = answer !== null && answer.entries.length > 0;
  return (
    <div id={id} className="mt-2 mb-0.5 border-s-2 ps-3 text-xs">
      {state.is === "failed" && <LoadFailed isQuiet text={t(`discover.look_errors.${reasonOf(state.error)}`, { host })} onRetry={onRetry} />}
      {hasEntries && (
        <ul className="mb-2 flex flex-col gap-1">
          {answer.entries.map(({ title, published }, index) => (
            <li key={index} className="flex gap-3">
              <span dir="auto" title={title} className="min-w-0 flex-1 truncate">{articleName(title.trim(), t)}</span>
              {published && (
                <span className="shrink-0 text-muted-foreground">{timeAgo(published, answer.at, i18n.language)}</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {/* Always there, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="text-pretty break-words text-muted-foreground">
        {state.is === "asking" && t("discover.asking", { host })}
        {answer && t(hasEntries ? "discover.asked" : "discover.asked_none", { host })}
      </p>
    </div>
  );
}
