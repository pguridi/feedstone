import { useTranslation } from "react-i18next";
import { CheckRow } from "@/components/CheckRow";
import { LoadFailed } from "@/components/LoadFailed";
import { ScreenBody } from "@/components/ScreenBody";
import type { Settings } from "../api";
import { languageIds } from "../i18n";
import { layouts } from "../layouts";
import { TopicSettings, type TopicSettingsProps } from "../topics/TopicSettings";
import { UpdateSettings } from "../updates/UpdateSettings";
import { BackgroundSettings } from "./BackgroundSettings";
import { Choices } from "./Choices";
import { useSettings } from "./context";
import { intervals } from "./interval";
import { LayoutDrawing } from "./LayoutDrawing";

const languages = ["auto", ...languageIds] as const;
const themes = ["auto", "light", "dark"] as const;
const layoutIds = Object.keys(layouts) as Settings["layout"][];

/** The settings of the app. Those for reading are changed beside the article. */
export function SettingsScreen({ topics }: { topics: TopicSettingsProps }) {
  const { t } = useTranslation();
  const { settings, change, reload } = useSettings();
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
            choices={layoutIds.map((value) => ({
              value, name: t(`settings.layout.${value}`), text: t(`settings.layout.${value}_text`),
              drawing: <LayoutDrawing layout={value} />,
            }))}
            onChange={(layout) => change({ layout })}
          />
          <CheckRow
            name={t("settings.list_pictures.title")}
            text={t("settings.list_pictures.text")}
            checked={settings.list_pictures}
            onChange={(list_pictures) => change({ list_pictures })}
          />
          <Choices
            title={t("settings.interval.title")}
            text={t("settings.interval.text")}
            value={settings.interval}
            choices={intervals.map((value) => ({
              value, name: t(`settings.interval.${value}`),
              text: value === "automatic" ? t("settings.interval.automatic_text") : undefined,
            }))}
            onChange={(interval) => change({ interval })}
          />
        </>
      ) : (
        <LoadFailed text={t("settings.load_failed")} onRetry={reload} />
      )}
      <TopicSettings {...topics} />
      <BackgroundSettings />
      <UpdateSettings />
    </ScreenBody>
  );
}
