import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ScreenBody } from "@/components/ScreenBody";
import { Choices } from "./Choices";
import { useSettings } from "./context";
import { LayoutDrawing } from "./LayoutDrawing";

const languages = ["auto", "en", "es", "pt"] as const;
const themes = ["auto", "light", "dark"] as const;
const layouts = ["one_list", "three_panes"] as const;

/** The settings of the app. The reader has its own. */
export function SettingsScreen() {
  const { t } = useTranslation();
  const { settings, failed, change, reload } = useSettings();
  return (
    <ScreenBody title={t("home.views.settings")}>
      {settings ? (
        <>
          <Choices
            title={t("settings.language.title")}
            text={t("settings.language.text")}
            value={settings.language}
            choices={languages.map((value) => ({ value, name: t(`settings.language.${value}`) }))}
            onChange={(language) => change({ language })}
          />
          <Choices
            title={t("settings.theme.title")}
            text={t("settings.theme.text")}
            value={settings.theme}
            choices={themes.map((value) => ({
              value, name: t(`settings.theme.${value}`), text: t(`settings.theme.${value}_text`),
            }))}
            onChange={(theme) => change({ theme })}
          />
          <Choices
            title={t("settings.layout.title")}
            text={t("settings.layout.text")}
            value={settings.layout}
            choices={layouts.map((value) => ({
              value, name: t(`settings.layout.${value}`), text: t(`settings.layout.${value}_text`),
              drawing: <LayoutDrawing layout={value} />,
            }))}
            onChange={(layout) => change({ layout })}
          />
        </>
      ) : failed ? (
        <div role="alert" className="flex flex-col items-start gap-3">
          <p className="text-pretty">{t("settings.load_failed")}</p>
          <Button size="sm" onClick={reload}>{t("home.try_again")}</Button>
        </div>
      ) : (
        <p role="status" className="text-muted-foreground">{t("settings.loading")}</p>
      )}
    </ScreenBody>
  );
}
