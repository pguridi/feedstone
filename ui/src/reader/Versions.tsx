import { cn } from "cn";
import { ArrowDownIcon, ArrowUpIcon } from "lucide-react";
import { type ComponentProps, useEffect, useEffectEvent, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ArticleHistory, VersionInfo } from "@/api";
import { CHANGE_KEYS } from "@/commands/commands";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cached, dayOf } from "@/home/time";
import { type Shortcut, shortcutLabel } from "@/keyboard/shortcuts";
import { useArticle } from "./blocks/context";
import { pieceLooks } from "./looks";
import { OwnWords } from "./OwnWords";
import type { VersionView } from "./useVersions";

const times = new Map<string, Intl.DateTimeFormat>();

/** The day and the time of a version. */
function useMoment() {
  const { i18n: { language } } = useTranslation();
  const time = cached(times, language, () => new Intl.DateTimeFormat(language, { hour: "numeric", minute: "2-digit" }));
  return (at: string) => {
    const day = dayOf(at, language);
    return day && `${day}, ${time.format(new Date(at))}`;
  };
}

const TextButton = (props: ComponentProps<"button">) => (
  <button
    type="button"
    className="rounded-xs text-start text-primary outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring/50"
    {...props}
  />
);

/** When the text was updated, or that a newer one waits. Nothing for the many articles that never changed. */
export function VersionLine({ history }: { history: ArticleHistory }) {
  const { count, updatedAt, compareWith, waiting } = history;
  const { t } = useTranslation();
  const { versions } = useArticle();
  const momentOf = useMoment();
  if (count < 2) return null;
  return (
    <OwnWords className={cn("flex flex-wrap gap-x-3 gap-y-0.5", waiting && "mt-3 border-t pt-2.5")}>
      {waiting ? (
        <span>{t(waiting.why === "short" ? "versions.newer_is_short" : "versions.newer_than_saved", { date: momentOf(waiting.seenAt) })}</span>
      ) : updatedAt && <span>{t("versions.updated", { date: momentOf(updatedAt) })}</span>}
      <span className="flex flex-wrap gap-x-3 gap-y-0.5">
        {compareWith && <TextButton onClick={() => versions.compare(compareWith)}>{t("versions.see")}</TextButton>}
        {waiting && <TextButton onClick={versions.showNewest}>{t("versions.show_newest")}</TextButton>}
        <VersionMenu history={history} />
      </span>
    </OwnWords>
  );
}

function VersionMenu({ history }: { history: ArticleHistory }) {
  const { t } = useTranslation();
  const { versions } = useArticle();
  const momentOf = useMoment();
  /** Those in the open menu. */
  const [all, setAll] = useState<VersionInfo[]>();
  const trigger = useRef<HTMLButtonElement>(null);
  const chosen = useRef<VersionInfo>(undefined);

  // It opens with its items, so that the first one takes the focus.
  const onOpenChange = async (open: boolean) => setAll(open ? await versions.list() : undefined);
  const isOpen = all !== undefined;
  /** Shows what the article has now, unless the menu was closed in the meantime. */
  const renew = useEffectEvent(() => {
    if (isOpen) void versions.list().then((now) => now && setAll((shown) => shown && now));
  });
  useEffect(() => renew(), [history]);
  /** When the menu is gone and the focus is back, or the menu would take it from the version. */
  const onClosed = (event: Event) => {
    event.preventDefault();
    // The line may be gone, or stand elsewhere, after a change of the article.
    if (trigger.current) trigger.current.focus({ preventScroll: true });
    else versions.refocus();
    if (chosen.current) versions.open(chosen.current);
    chosen.current = undefined;
  };
  const hasBoth = new Set(all?.map(({ source }) => source)).size > 1;
  const notesOn = ({ id, isNewest, isFirst, isRead, isSaved, source }: VersionInfo) => [
    isNewest && t("versions.newest"), isFirst && t("versions.first"), isRead && id !== null && t("versions.read"), isSaved && t("versions.saved"),
    hasBoth && t(source === "page" ? "versions.from_page" : "versions.from_feed"),
  ].filter(Boolean).join(". ");

  return (
    <DropdownMenu open={isOpen} onOpenChange={(open) => void onOpenChange(open)}>
      <DropdownMenuTrigger asChild>
        <TextButton ref={trigger}>{t("versions.count", { count: history.count })}</TextButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        collisionPadding={12}
        aria-label={t("versions.title")}
        aria-labelledby={undefined}
        onCloseAutoFocus={onClosed}
        className="min-w-56 data-[state=closed]:animate-none"
      >
        <DropdownMenuRadioGroup value="">
          {all?.map((version) => {
            const notes = notesOn(version);
            return (
              <DropdownMenuRadioItem key={version.id} value={version.id ?? ""} onSelect={() => (chosen.current = version)} className="text-[0.8125rem]">
                <span>
                  <span className="block">{momentOf(version.seenAt)}</span>
                  {notes && <span className="block text-xs text-muted-foreground">{notes}</span>}
                </span>
              </DropdownMenuRadioItem>
            );
          })}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Below the toolbar while something else than the article is shown. It says what, and leads back. */
export function VersionBar({ view, waits, titleId, onCompare, onStep, onClose }: {
  view: VersionView;
  /** Whether the article does not show its newest text. */
  waits: boolean;
  /** For the sentence that says what is shown. */
  titleId: string;
  onCompare: (id: string) => void;
  onStep: (by: 1 | -1) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const momentOf = useMoment();
  const isOld = view.kind === "old";
  const changes = isOld ? null : view.changes;
  const back = !isOld ? "versions.close" : waits ? "versions.back_to_shown" : "versions.back";
  return (
    <div className="-mx-3 mt-1 -mb-2 flex w-[calc(100%+1.5rem)] flex-wrap items-center gap-x-3 gap-y-1 border-y bg-muted py-1.5 ps-5 pe-3 text-[0.8125rem]">
      <p id={titleId}>
        {isOld
          ? t("versions.old", { date: momentOf(view.seenAt) })
          : t("versions.comparing", { from: momentOf(view.from), to: momentOf(view.to) })}
      </p>
      {changes?.hasChangedWords && (
        <p aria-hidden className="flex flex-wrap gap-x-2">
          <del className={pieceLooks.removed}>{t("versions.removed")}</del>
          <ins className={pieceLooks.added}>{t("versions.added")}</ins>
        </p>
      )}
      <div className="ms-auto flex flex-wrap items-center gap-1">
        {isOld && !waits && (
          <Button variant="ghost" size="sm" wraps className="font-normal" onClick={() => onCompare(view.article.version!)}>{t("versions.compare")}</Button>
        )}
        {!isOld && !!changes?.count && <Steps at={view.at} count={changes.count} onStep={onStep} />}
        <Button variant="outline" size="sm" wraps className="font-normal" onClick={onClose}>{t(back)}</Button>
      </div>
    </div>
  );
}

function Steps({ at, count, onStep }: { at: number; count: number; onStep: (by: 1 | -1) => void }) {
  const { t } = useTranslation();
  const hint = (name: string, key: Shortcut) => t("commands.with_key", { name, key: shortcutLabel(key) });
  return (
    <>
      <span className="me-1 text-muted-foreground tabular-nums">{t("versions.at", { at: at + 1, count })}</span>
      <Button variant="ghost" size="icon-sm" aria-label={t("commands.names.previous_change")} title={hint(t("commands.names.previous_change"), CHANGE_KEYS.previous)} disabled={at === 0} onClick={() => onStep(-1)}>
        <ArrowUpIcon aria-hidden />
      </Button>
      <Button variant="ghost" size="icon-sm" aria-label={t("commands.names.next_change")} title={hint(t("commands.names.next_change"), CHANGE_KEYS.next)} disabled={at === count - 1} onClick={() => onStep(1)}>
        <ArrowDownIcon aria-hidden />
      </Button>
    </>
  );
}
