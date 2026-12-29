import { useId } from "react";
import { useTranslation } from "react-i18next";
import { CheckRow } from "@/components/CheckRow";
import { useSettings } from "../settings/context";
import { UpdateStatus } from "./UpdateStatus";
import { useUpdates } from "./useUpdates";

/** Which app this is, and how it gets its updates. */
export function UpdateSettings() {
  const { t } = useTranslation();
  const { info } = useUpdates();
  const { settings, change } = useSettings();
  const id = useId();
  if (!info) return null;
  return (
    <section aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`} className="text-[0.9375rem] font-semibold">{t("updates.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">
        {t("updates.version", { version: info.version })} {t(`updates.${info.channel}`)}
      </p>
      {settings && info.channel !== "local" && (
        <div className="mt-3">
          <CheckRow
            name={t("updates.automatic")}
            text={t("updates.automatic_text")}
            checked={settings.check_updates}
            onChange={(check_updates) => change({ check_updates })}
          />
        </div>
      )}
      <div className="mt-3">
        <UpdateStatus />
      </div>
    </section>
  );
}
