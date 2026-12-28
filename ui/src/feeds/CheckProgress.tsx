import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Api } from "../api";
import { useApi } from "../api/context";

/** The most feeds that waited since none did. It outlives the screen, so that coming back goes on counting. */
const highest = new WeakMap<Api, number>();

/**
 * How many new feeds were checked, such as after an import. `unchecked` is that of `Unread`: show
 * this only once it is known, because 0 means that all were.
 */
export function CheckProgress({ unchecked }: { unchecked: number }) {
  const { t, i18n } = useTranslation();
  const api = useApi();
  const total = unchecked && Math.max(unchecked, highest.get(api) ?? 0);
  useEffect(() => void highest.set(api, total), [api, total]);

  const [hasCounted, setHasCounted] = useState(false);
  if (unchecked > 0 && !hasCounted) setHasCounted(true);

  const { format } = new Intl.NumberFormat(i18n.language);
  return (
    <>
      {unchecked > 0 && (
        <p className="text-muted-foreground tabular-nums">
          {t("feeds.progress", { checked: format(total - unchecked), total: format(total) })}
        </p>
      )}
      {/* A screen reader hears the end, and not each step. */}
      <p role="status" className="sr-only">{unchecked === 0 && hasCounted && t("feeds.progress_done")}</p>
    </>
  );
}
