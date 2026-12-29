import { CheckIcon, ChevronDownIcon, PlusIcon } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Choice } from "@/components/Choice";
import { LoadFailed } from "@/components/LoadFailed";
import { Button } from "@/components/ui/button";
import { cn } from "cn";
import type { FeedInfo, Topics } from "../api";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";
import { type NamedTopic, useTopicList } from "./list";
import type { ChosenTopics } from "./useTopics";

/** The name of the section, for who leads to it. */
export const TOPICS_TITLE = "your-topics";

export type TopicSettingsProps = {
  choice: ChosenTopics;
  feeds: FeedInfo[] | null;
  /** Shows the feeds of a topic in Discover. */
  onFind: (topic: string) => void;
  /** Shows the feeds without a topic. */
  onShowWithout: () => void;
};

/** What the user wants to read about. */
export function TopicSettings({ choice, ...props }: TopicSettingsProps) {
  const { t } = useTranslation();
  const { topics, failed, load, retry, show } = choice;
  useEffect(() => show("stays"), [show]);
  const hasProblem = failed || retry !== null;
  const hadProblem = useRef(hasProblem);
  // The button to try again went away with the focus.
  useLayoutEffect(() => {
    if (hadProblem.current && !hasProblem && document.activeElement === document.body) {
      document.getElementById(TOPICS_TITLE)!.focus({ preventScroll: true });
    }
    hadProblem.current = hasProblem;
  }, [hasProblem]);
  return (
    <section aria-labelledby={TOPICS_TITLE}>
      <h2 id={TOPICS_TITLE} tabIndex={-1} className="text-[0.9375rem] font-semibold">{t("settings.topics.title")}</h2>
      <p className="mt-1 text-pretty text-muted-foreground">{t("settings.topics.text")}</p>
      {failed && <div className="mt-3"><LoadFailed text={t("settings.topics.load_failed")} onRetry={load} /></div>}
      {!topics && !failed && <p role="status" className="mt-3 text-muted-foreground">{t("settings.topics.loading")}</p>}
      {topics && <TopicChoices topics={topics} choice={choice} {...props} />}
      {/* The list can be long, so this stays where it can be seen. */}
      {retry && <div className="sticky bottom-0 -mx-3 mt-3 border-t bg-background px-3 py-3"><LoadFailed text={t("settings.topics.not_stored")} onRetry={retry} /></div>}
    </section>
  );
}

function TopicChoices({ topics, choice: { chosen, choose }, feeds, onFind, onShowWithout }: TopicSettingsProps & { topics: Topics }) {
  const { t } = useTranslation();
  const list = useTopicList();
  const all = [...list.values()];
  const above = (id: string) => list.get(id)?.parent;
  /** Those of the first level whose second level shows. What is chosen there can be seen from the start. */
  const [open, setOpen] = useState<ReadonlySet<string>>(() =>
    new Set(chosen.flatMap((id) => above(id) ?? [])));
  const isIncluded = ({ parent }: NamedTopic) => parent !== null && chosen.includes(parent);
  /** Whether its articles are picked. */
  const isOn = (topic: NamedTopic) => chosen.includes(topic.id) || isIncluded(topic);
  const uid = useId();

  /** Chooses a topic, or takes it back. One of the first level takes the place of those below it. */
  const toggle = (id: string) =>
    choose(chosen.includes(id) ? chosen.filter((other) => other !== id) : [...chosen.filter((other) => above(other) !== id), id]);

  /** Those of the start stay, chosen or not, so that the list does not move under the pointer. */
  const [suggested] = useState(() =>
    topics.suggested.flatMap((id) => list.get(id) ?? []).filter((topic) => !isOn(topic)));

  const total = feeds?.length ?? 0;
  const known = feeds?.filter(({ topics }) => topics.length > 0).length ?? 0;
  const withNone = feeds?.filter(({ topicChoice }) => topicChoice.type === "none").length ?? 0;
  const without = total - known - withNone;

  const row = (topic: NamedTopic) => {
    const { id, name } = topic;
    const below = all.filter(({ parent }) => parent === id);
    const isChosen = chosen.includes(id);
    const isOpen = open.has(id);
    const count = topics.feeds[id] ?? 0;
    const chosenBelow = below.filter((one) => chosen.includes(one.id)).length;
    const words = [
      below.length > 0 && isChosen && t("settings.topics.all"),
      !isChosen && chosenBelow > 0 && t("settings.topics.chosen_below", { count: chosenBelow }),
      count > 0 ? t("discover.feeds", { count }) : (isChosen || chosenBelow === 0) && t("settings.topics.none"),
    ];
    return (
      <li key={id}>
        <div className="flex items-start gap-1">
          <div className="min-w-0 flex-1">
            <Choice
              name={name} text={words.filter(Boolean).join(" · ")}
              checked={isOn(topic)} disabled={isIncluded(topic)} onChange={() => toggle(id)}
            />
          </div>
          {/* Its room stays also without it, so that the numbers stand in one column. */}
          <div className="size-8 shrink-0">
            {below.length > 0 && (
              <Button
                variant="ghost" size="icon-sm" className="text-muted-foreground"
                aria-label={t("settings.topics.below", { topic: name })}
                aria-expanded={isOpen} aria-controls={isOpen ? `${uid}-${id}` : undefined}
                onClick={() => setOpen(new Set(isOpen ? [...open].filter((other) => other !== id) : [...open, id]))}
              >
                <ChevronDownIcon className={cn("transition-transform", isOpen && "rotate-180")} />
              </Button>
            )}
          </div>
        </div>
        {isChosen && count === 0 && (
          <Button size="xs" variant="outline" wraps className="mb-2 ms-9" onClick={() => onFind(id)} onKeyDown={ignoreHeldKey}>
            {t("settings.topics.find", { topic: name })}
          </Button>
        )}
        {isOpen && <ul id={`${uid}-${id}`} className="ps-6">{below.map(row)}</ul>}
      </li>
    );
  };

  return (
    <>
      {suggested.length > 0 && (
        <div role="group" aria-labelledby={`${uid}-suggested`} className="mt-3 flex flex-wrap items-center gap-1.5">
          <span id={`${uid}-suggested`} className="me-1 text-muted-foreground">{t("settings.topics.suggested")}</span>
          {suggested.map((topic) => {
            const { id, name, parent } = topic;
            const isFixed = isIncluded(topic);
            const Icon = isOn(topic) ? CheckIcon : PlusIcon;
            return (
              <Button
                key={id} size="xs" variant="outline" wraps aria-pressed={isOn(topic)} aria-disabled={isFixed || undefined}
                onClick={() => {
                  if (isFixed) return;
                  if (parent) setOpen(new Set([...open, parent]));
                  toggle(id);
                }}
                onKeyDown={ignoreHeldKey}
              >
                <Icon aria-hidden />
                <bdi className="min-w-0 wrap-anywhere">{name}</bdi>
              </Button>
            );
          })}
        </div>
      )}
      <ul className="-mx-3 mt-3">{all.filter(({ parent }) => parent === null).map(row)}</ul>
      {total > 0 && (
        <div className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-2">
          <p className="text-muted-foreground">
            {total === 1
              ? t(`settings.topics.${without > 0 ? "only_without" : withNone > 0 ? "only_none" : "only_known"}`)
              : [
                  t("settings.topics.known", { count: known, total }),
                  withNone > 0 && t("settings.topics.chose_none", { count: withNone, none: t("feeds.topic.none") }),
                ].filter(Boolean).join(" ")}
          </p>
          {without > 0 && (
            <Button size="sm" variant="outline" wraps onClick={onShowWithout} onKeyDown={ignoreHeldKey}>
              {total === 1 ? t("settings.topics.show_only")
                : without === 1 ? t("settings.topics.show_remaining")
                : t("settings.topics.show_others", { count: without })}
            </Button>
          )}
        </div>
      )}
    </>
  );
}
