import { useCallback, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailed } from "@/components/LoadFailed";
import { Button } from "@/components/ui/button";
import type { Catalogue, CatalogueTopic, ReadingLanguage } from "../api";
import { useApi } from "../api/context";
import { type Language, languageIds } from "../i18n";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";
import { useSettings } from "../settings/context";
import { useReadingLanguages } from "../settings/useReadingLanguages";
import type { Starting } from "./useStart";

/** What somebody without feeds can choose. */
type Offer = {
  topics: CatalogueTopic[];
  /** `topic` is the main one, or the one above it. */
  feeds: { id: string; topic: string; language: ReadingLanguage }[];
};

function offerOf({ topics, feeds }: Catalogue): Offer {
  const above = new Map(topics.map(({ id, parent }) => [id, parent ?? id]));
  return {
    topics: topics.filter(({ parent }) => parent === null),
    feeds: feeds
      .filter(({ firstRun }) => firstRun)
      .map(({ id, topics: [main = ""], language }) => ({ id, topic: above.get(main) ?? main, language })),
  };
}

const toggled = <T,>(all: T[], one: T) => (all.includes(one) ? all.filter((other) => other !== one) : [...all, one]);

function Choice({ name, text, checked, disabled, onChange }: {
  name: string;
  text?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: () => void;
}) {
  const id = useId();
  return (
    <label className="flex items-baseline gap-2.5 rounded-[7px] px-3 py-2 hover:bg-foreground/4 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-ring has-disabled:text-muted-foreground has-disabled:hover:bg-transparent">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        aria-labelledby={id}
        aria-describedby={text && `${id}-text`}
        onChange={onChange}
        // Not behind the bar with Start when it gets the focus.
        className="size-3.5 shrink-0 translate-y-0.5 scroll-mt-4 scroll-mb-24 accent-primary outline-none"
      />
      <span id={id} className="font-medium">{name}</span>
      {text && <span id={`${id}-text`} className="ms-auto max-w-1/2 shrink-0 text-end text-xs text-muted-foreground">{text}</span>}
    </label>
  );
}

/** Offers topics to somebody without feeds, and follows the feeds of the catalogue for those that they choose. */
export function FirstRun({ starting }: { starting: Starting }) {
  const { t, i18n } = useTranslation();
  const api = useApi();
  const { change } = useSettings();
  const [offer, setOffer] = useState<Offer | "failed" | null>(null);
  const { state, show, seeAll, topics: chosen, setTopics: setChosen } = starting;
  const { languages, toggle } = useReadingLanguages(starting.languages);
  // There are feeds then, so this goes away.
  useEffect(() => show("leaves"), [show]);

  const load = useCallback(
    () =>
      api.catalogue().then(
        (all) => setOffer(offerOf(all)),
        () => setOffer("failed"),
      ),
    [api],
  );
  useEffect(() => void load(), [load]);

  const readable = offer === null || offer === "failed" ? [] : offer.feeds.filter(({ language }) => languages.includes(language));
  const wanted = readable.filter(({ topic }) => chosen.includes(topic));

  async function start() {
    // In the order of the screen, not in that of the clicks.
    const reading = languageIds.filter((language) => languages.includes(language));
    if (await starting.start(wanted.map(({ id }) => id))) change({ reading });
  }

  return (
    <section aria-labelledby="starter">
      <h2 id="starter" className="text-[0.9375rem] font-semibold">{t("starter.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">{t("starter.text")}</p>
      {offer === "failed" && <div className="mt-4"><LoadFailed text={t("starter.load_failed")} onRetry={load} /></div>}
      {offer === null && <p role="status" className="mt-4 text-muted-foreground">{t("starter.loading")}</p>}
      {offer !== null && offer !== "failed" && (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void start();
          }}
        >
          <fieldset className="mt-5">
            <legend className="font-medium">{t("starter.languages")}</legend>
            <div className="-mx-3 mt-1 flex flex-wrap">
              {languageIds.map((language) => (
                <Choice
                  key={language}
                  name={t(`starter.reads.${language}`)}
                  checked={languages.includes(language)}
                  onChange={() => toggle(language)}
                />
              ))}
            </div>
          </fieldset>
          <fieldset className="mt-4">
            <legend className="font-medium">{t("starter.topics_title")}</legend>
            <div className="-mx-3 mt-1 grid grid-cols-[repeat(auto-fill,minmax(min(15rem,100%),1fr))] gap-x-4">
              {offer.topics.map(({ id, name }) => {
                const count = readable.filter(({ topic }) => topic === id).length;
                return (
                  <Choice
                    key={id}
                    name={name[i18n.language as Language]}
                    text={count > 0 ? t("starter.feeds", { count }) : t("starter.none")}
                    checked={count > 0 && chosen.includes(id)}
                    disabled={count === 0}
                    onChange={() => setChosen(toggled(chosen, id))}
                  />
                );
              })}
            </div>
          </fieldset>
          {/* In view beside the long list of topics. */}
          <div className="sticky bottom-0 mt-3 border-t bg-background py-3">
            <div className="flex items-center gap-3">
              <Button
                type="submit" disabled={wanted.length === 0} aria-disabled={state === "adding"}
                className="aria-disabled:opacity-50" onKeyDown={ignoreHeldKey}
              >
                {t("starter.start")}
              </Button>
              <p role="status" className="text-muted-foreground tabular-nums">
                {wanted.length > 0 ? t("starter.chosen", { count: wanted.length }) : t("starter.choose")}
              </p>
            </div>
            {state === "failed" && <p role="alert" className="mt-2 text-destructive">{t("starter.failed")}</p>}
          </div>
          <Button type="button" size="sm" variant="outline" onClick={seeAll} onKeyDown={ignoreHeldKey}>
            {t("starter.see_all")}
          </Button>
        </form>
      )}
    </section>
  );
}
