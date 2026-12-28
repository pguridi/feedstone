import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CheckRow } from "@/components/CheckRow";
import { toErrorCode } from "../api/errors";
import { useApi } from "../api/context";
import { useSettings } from "./context";

/** What the app does without its window. */
export function BackgroundSettings() {
  const { t } = useTranslation();
  const { settings, change } = useSettings();
  const login = useLogin();
  const id = useId();
  if (!settings && login.isOn === undefined) return null;
  return (
    <section aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`} className="text-[15px] font-semibold">{t("settings.background.title")}</h2>
      <div className="mt-3">
        {settings && (
          <CheckRow
            name={t("settings.background.keep_running")}
            text={t("settings.background.keep_running_text")}
            checked={settings.keep_running}
            onChange={(keep_running) => change({ keep_running })}
          />
        )}
        {login.isOn !== undefined && (
          <CheckRow
            name={t("settings.background.login")}
            text={t("settings.background.login_text")}
            checked={login.isOn}
            onChange={(on) => void login.set(on)}
          />
        )}
        {login.failure && (
          <p role="alert" className="mt-1 text-pretty text-destructive">{t(`settings.background.${login.failure}`)}</p>
        )}
      </div>
    </section>
  );
}

/** Whether the app opens at login. The system keeps that, and not the settings of the app. */
function useLogin() {
  const api = useApi();
  /** Undefined until it is known, and where the app cannot do it. */
  const [isOn, setIsOn] = useState<boolean>();
  const [failure, setFailure] = useState<"login_failed" | "login_move">();
  const isBusy = useRef(false);

  useEffect(() => {
    api.launchAtLogin().then(setIsOn, () => {});
  }, [api]);

  async function set(on: boolean) {
    if (isBusy.current) return;
    isBusy.current = true;
    setIsOn(on);
    setFailure(undefined);
    try {
      const now = await api.setLaunchAtLogin(on);
      setIsOn(now);
      if (now !== on) setFailure("login_failed");
    } catch (error) {
      setFailure(toErrorCode(error) === "refused" ? "login_move" : "login_failed");
      setIsOn(await api.launchAtLogin().catch(() => !on));
    }
    isBusy.current = false;
  }

  return { isOn, failure, set };
}
