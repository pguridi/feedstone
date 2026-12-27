import { useEffect, useLayoutEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Home, Settings } from "./api";
import { useApi } from "./api/context";
import { resolveLanguage } from "./i18n";
import { applyTheme } from "./theme";

/** Applies the settings and lists the articles. The layouts take over from here. */
export function App() {
  const api = useApi();
  const { t, i18n } = useTranslation();
  const [settings, setSettings] = useState<Settings>();
  const [home, setHome] = useState<Home>();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    api.settings().then(setSettings, () => setFailed(true));
  }, [api]);

  useEffect(() => {
    const load = () =>
      api.home(null).then(
        (next) => {
          setHome(next);
          setFailed(false);
        },
        () => setFailed(true),
      );
    void load();
    return api.onArticlesChanged(load);
  }, [api]);

  useEffect(() => {
    if (settings) void i18n.changeLanguage(resolveLanguage(settings.language));
  }, [settings, i18n]);

  // Before the first paint, so that a dark system does not flash white.
  const theme = settings?.theme ?? "auto";
  useLayoutEffect(() => applyTheme(theme), [theme]);

  const cards = home && [...home.priority, ...home.rest];
  return (
    <main className="mx-auto max-w-3xl p-8">
      <h1 className="mb-4 text-lg font-semibold">{t("home.title")}</h1>
      {failed && <p role="alert">{t("home.error")}</p>}
      {!failed && !cards && <p role="status">{t("home.loading")}</p>}
      {cards?.length === 0 && <p className="text-muted-foreground">{t("home.empty")}</p>}
      <ul>
        {cards?.map((card) => (
          <li key={card.id} className="py-2">
            <p dir="auto" className="truncate font-medium">
              {card.title}
            </p>
            <p dir="auto" className="truncate text-xs text-muted-foreground">
              {card.site}
            </p>
          </li>
        ))}
      </ul>
    </main>
  );
}
