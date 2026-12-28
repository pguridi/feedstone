import { useId } from "react";
import { useTranslation } from "react-i18next";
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
      <h2 id={`${id}-title`} className="text-[15px] font-semibold">{t("updates.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">
        {t("updates.version", { version: info.version })} {t(`updates.${info.channel}`)}
      </p>
      {settings && info.channel !== "local" && (
        <label className="-mx-3 mt-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-2.5 rounded-[7px] px-3 py-2 hover:bg-foreground/4 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring">
          <input
            type="checkbox"
            checked={settings.check_updates}
            aria-labelledby={`${id}-automatic`}
            aria-describedby={`${id}-automatic-text`}
            onChange={(event) => change({ check_updates: event.target.checked })}
            className="mt-[3px] size-3.5 accent-primary outline-none"
          />
          <span>
            <span id={`${id}-automatic`} className="font-medium">{t("updates.automatic")}</span>
            <span id={`${id}-automatic-text`} className="block text-pretty text-muted-foreground">
              {t("updates.automatic_text")}
            </span>
          </span>
        </label>
      )}
      <div className="mt-3">
        <UpdateStatus />
      </div>
    </section>
  );
}
