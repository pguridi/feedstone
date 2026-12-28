import { useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import type { LookEntry } from "../api";
import { useApi } from "../api/context";
import { articleName } from "../home/name";
import { timeAgo } from "../home/time";

type State = { is: "new" | "asking" | "failed" } | { is: "there"; entries: LookEntry[]; at: number };

/** The latest articles of a feed that is not followed. Its site is asked when they are opened, and once is enough. */
export function useLook(id: string) {
  const api = useApi();
  const [isOpen, setOpen] = useState(false);
  const [state, setState] = useState<State>({ is: "new" });

  /** A failure stays until the new answer is there, because its button has the focus. */
  const ask = async () => {
    try {
      const entries = await api.lookAtCatalogue(id);
      setState({ is: "there", entries, at: Date.now() });
    } catch {
      setState({ is: "failed" });
    }
  };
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

/** What the site answered, below the row of its feed. */
export function Look({ id, host, state, onRetry }: {
  id: string;
  host: string;
  state: State;
  onRetry: () => Promise<void>;
}) {
  const { t, i18n } = useTranslation();
  const entries = state.is === "there" ? state.entries : [];
  const asked = entries.length > 0 ? "discover.asked" : "discover.asked_none";
  return (
    <div id={id} className="mt-2 mb-0.5 border-s-2 ps-3 text-xs">
      {state.is === "failed" && <LoadFailed isQuiet text={t("discover.look_failed", { host })} onRetry={onRetry} />}
      {entries.length > 0 && (
        <ul className="mb-2 flex flex-col gap-1">
          {entries.map(({ title, published }, index) => (
            <li key={index} className="flex gap-3">
              <span dir="auto" title={title} className="min-w-0 flex-1 truncate">{articleName(title, t)}</span>
              {state.is === "there" && published && (
                <span className="shrink-0 text-muted-foreground">{timeAgo(published, state.at, i18n.language)}</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {/* Always there, because screen readers can miss the text of a region that just appeared. */}
      <p role="status" className="text-pretty break-words text-muted-foreground">
        {state.is === "asking" && t("discover.asking", { host })}
        {state.is === "there" && t(asked, { host })}
      </p>
    </div>
  );
}
