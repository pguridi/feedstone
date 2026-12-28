import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useUpdates } from "./useUpdates";

/** Looks for an update or restarts into it, and says how that goes. */
export function UpdateStatus() {
  const { t } = useTranslation();
  const { info, progress, check, restart } = useUpdates();
  if (!info || info.channel === "local") return null;
  const isBusy = progress.is === "checking" || progress.is === "restarting";
  const text =
    progress.is === "failed" ? t(`updates.errors.${progress.error}`)
    : progress.is !== "idle" ? t(`updates.${progress.is}`)
    : info.ready ? t("updates.ready", { version: info.ready })
    : "";
  return (
    <div className="flex flex-col items-start gap-2">
      <div className="flex gap-2">
        {info.ready && (
          <Button size="sm" aria-disabled={isBusy} onClick={() => void restart()}>
            {t("updates.restart")}
          </Button>
        )}
        <Button size="sm" variant="outline" aria-disabled={isBusy} onClick={check}>
          {t("commands.names.check_updates")}
        </Button>
      </div>
      <p role="status" className="text-pretty text-muted-foreground">{text}</p>
    </div>
  );
}
