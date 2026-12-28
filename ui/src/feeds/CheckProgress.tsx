import { useState } from "react";
import { useTranslation } from "react-i18next";

/**
 * How many new feeds were checked, of the `total` of `useCheckTotal`. Show this only once
 * `unchecked` is known, because 0 means that all were.
 */
export function CheckProgress({ unchecked, total }: { unchecked: number; total: number }) {
  const { t, i18n } = useTranslation();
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
