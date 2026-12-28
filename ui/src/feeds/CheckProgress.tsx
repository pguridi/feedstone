import { useState } from "react";
import { useTranslation } from "react-i18next";

/**
 * How many new feeds were checked, of the `total` of `useCheckTotal`. Show this only once
 * `unchecked` is known, because 0 means that all were.
 */
export function CheckProgress({ unchecked, total }: { unchecked: number; total: number }) {
  const { t } = useTranslation();
  const [hasCounted, setHasCounted] = useState(false);
  if (unchecked > 0 && !hasCounted) setHasCounted(true);

  return (
    <>
      {unchecked > 0 && (
        <p className="text-muted-foreground tabular-nums">
          {t("feeds.progress", { checked: total - unchecked, total })}
        </p>
      )}
      {/* A screen reader hears the end, and not each step. */}
      <p role="status" className="sr-only">{unchecked === 0 && hasCounted && t("feeds.progress_done")}</p>
    </>
  );
}
