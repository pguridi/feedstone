import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { Progress } from "./useCheckProgress";

/** How many new feeds were checked. Shows nothing once all were. */
export function CheckProgress({ unchecked, total }: NonNullable<Progress>) {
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
