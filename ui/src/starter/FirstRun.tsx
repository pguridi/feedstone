import { useCallback, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { LoadFailed } from "@/components/LoadFailed";
import { Button } from "@/components/ui/button";
import type { ReadingLanguage, StarterTopic } from "../api";
import { useApi } from "../api/context";
import { type Language, languageIds } from "../i18n";
import en from "../locales/en.json";
import { useSettings } from "../settings/context";

type TopicId = keyof typeof en.starter.topics;
type Topic = StarterTopic & { id: TopicId };

/** A newer list can have topics without a name here. */
const isKnown = (topic: StarterTopic): topic is Topic => Object.hasOwn(en.starter.topics, topic.id);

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
        className="size-3.5 shrink-0 translate-y-0.5 accent-primary outline-none"
      />
      <span id={id} className="font-medium">{name}</span>
      {text && <span id={`${id}-text`} className="ms-auto text-end text-xs text-muted-foreground">{text}</span>}
    </label>
  );
}

/** Offers topics to somebody without feeds, and adds the bundled feeds of those that they choose. */
export function FirstRun({ onStarted }: { onStarted: () => void }) {
  const { t, i18n } = useTranslation();
  const api = useApi();
  const { settings, change } = useSettings();
  const [topics, setTopics] = useState<Topic[] | null>(null);
  const [hasFailed, setHasFailed] = useState(false);
  const [chosen, setChosen] = useState<TopicId[]>([]);
  /** Null until the user changes them. */
  const [ownLanguages, setOwnLanguages] = useState<ReadingLanguage[] | null>(null);
  const [state, setState] = useState<"idle" | "adding" | "failed">("idle");

  const load = useCallback(
    () =>
      api.starterTopics().then(
        (all) => {
          setTopics(all.filter(isKnown));
          setHasFailed(false);
        },
        () => setHasFailed(true),
      ),
    [api],
  );
  useEffect(() => void load(), [load]);

  const reading = settings?.reading.length ? settings.reading : [i18n.language as Language];
  const languages = ownLanguages ?? reading;
  const countOf = ({ feeds }: Topic) => feeds.filter(({ language }) => languages.includes(language)).length;
  const wanted = topics?.filter((topic) => chosen.includes(topic.id) && countOf(topic) > 0) ?? [];

  async function start() {
    if (state === "adding") return;
    setState("adding");
    // In the order of the screen, not in that of the clicks.
    const inOrder = languageIds.filter((language) => languages.includes(language));
    try {
      const count = await api.addStarter(wanted.map(({ id }) => id), inOrder);
      change({ reading: inOrder });
      toast.success(t("starter.started", { count }));
      onStarted();
    } catch {
      setState("failed");
    }
  }

  return (
    <section aria-labelledby="starter">
      <h2 id="starter" className="text-[15px] font-semibold">{t("starter.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">{t("starter.text")}</p>
      {hasFailed && <div className="mt-4"><LoadFailed text={t("starter.load_failed")} onRetry={load} /></div>}
      {!hasFailed && !topics && <p role="status" className="mt-4 text-muted-foreground">{t("starter.loading")}</p>}
      {!hasFailed && topics && (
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
                  name={t(`settings.language.${language}`)}
                  checked={languages.includes(language)}
                  onChange={() => setOwnLanguages(toggled(languages, language))}
                />
              ))}
            </div>
          </fieldset>
          <fieldset className="mt-4">
            <legend className="font-medium">{t("starter.topics_title")}</legend>
            <div className="-mx-3 mt-1 grid grid-cols-2 gap-x-4">
              {topics.map((topic) => {
                const count = countOf(topic);
                return (
                  <Choice
                    key={topic.id}
                    name={t(`starter.topics.${topic.id}`)}
                    text={count > 0 ? t("starter.feeds", { count }) : t("starter.none")}
                    checked={count > 0 && chosen.includes(topic.id)}
                    disabled={count === 0}
                    onChange={() => setChosen(toggled(chosen, topic.id))}
                  />
                );
              })}
            </div>
          </fieldset>
          <Button
            type="submit" disabled={wanted.length === 0} aria-disabled={state === "adding"}
            className="mt-4 aria-disabled:opacity-50"
          >
            {t("starter.start")}
          </Button>
          {state === "failed" && <p role="alert" className="mt-3 text-destructive">{t("starter.failed")}</p>}
        </form>
      )}
    </section>
  );
}
