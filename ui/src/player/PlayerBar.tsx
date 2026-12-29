import { cn } from "cn";
import { Loader2Icon, PauseIcon, PlayIcon, XIcon } from "lucide-react";
import { Slider } from "radix-ui";
import { type Ref, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Command, Commands } from "@/commands/commands";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { articleName } from "@/home/name";
import { useStable } from "@/hooks/useStable";
import { shortcutLabel } from "@/keyboard/shortcuts";
import { usePlayerState, usePlayerTime } from "./context";
import { failureKey } from "./failures";
import { BACK, FORWARD } from "./mediaSession";
import type { Player } from "./player";
import { clockTime, spokenTime } from "./time";
import { soundName } from "./soundName";
import type { Track } from "./tracks";
import { useSpeed } from "./useSpeed";

const speeds = [0.75, 1, 1.25, 1.5, 1.75, 2];

/**
 * What plays, below the lists and the reader. It takes its room from them, so it covers nothing. With large
 * letters in a narrow window, `@max-player`, it keeps to one row: what the bar also says elsewhere goes.
 */
export function PlayerBar({ player, track, commands, onOpen, onOpenOriginal, onClose }: {
  player: Player;
  track: Track;
  commands: Commands;
  /** Opens the article. */
  onOpen: () => void;
  onOpenOriginal: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { isOn, isWaiting, failure } = usePlayerState(player);
  const title = articleName(track.title, t);
  const sound = soundName(track, t);
  const playPause = useRef<HTMLButtonElement>(null);
  /** The slider or a failure can go away while it has the focus. This runs before it is taken off the page. */
  const keepFocus = useCallback((slot: HTMLElement | null) => () => {
    if (slot?.contains(document.activeElement)) playPause.current?.focus({ preventScroll: true });
  }, []);
  return (
    <section aria-label={t("player.title")} className="@container shrink-0">
      <div className="flex min-h-16 items-center gap-x-3 border-t bg-background px-3 py-2 text-[0.8125rem] @max-player:gap-x-1 @max-player:px-1">
        <div className="flex items-center gap-0.5">
          <Skip command={commands.skip_back} name={t("commands.names.skip_back")} seconds={BACK} />
          <PlayPause ref={playPause} isOn={isOn} isWaiting={isWaiting} command={commands.play_pause} />
          <Skip command={commands.skip_forward} name={t("commands.names.skip_forward")} seconds={FORWARD} />
        </div>
        <p role="status" className="sr-only">{isWaiting && t("player.loading")}</p>
        <div className="grid min-w-0 flex-1 gap-0.5">
          <div className="flex min-w-0 items-baseline gap-2">
            <button type="button" title={title} onClick={onOpen} className="min-w-0 cursor-default rounded-sm text-start hover:underline">
              <span dir="auto" className="block truncate font-medium">{title}</span>
            </button>
            {sound && <span className="shrink-0 text-xs text-muted-foreground @max-player:hidden">{sound}</span>}
            {track.site && <span dir="auto" className="max-w-[35%] shrink-0 truncate text-xs text-muted-foreground @max-player:hidden">{track.site}</span>}
          </div>
          {/* Another file is another slider, or a move of this one would end there. */}
          <div key={failure === null ? `${track.articleId} ${track.item}` : "failure"} ref={keepFocus}>
            {failure === null ? (
              <Progress player={player} track={track} />
            ) : (
              <Failure text={t(failureKey(failure))} onRetry={player.resume} onOpenOriginal={track.hasOriginal ? onOpenOriginal : null} />
            )}
          </div>
        </div>
        <div className="flex items-center gap-0.5">
          <Speed player={player} />
          <Button variant="ghost" size="icon-sm" className="@max-player:w-6" title={t("player.close")} aria-label={t("player.close")} onClick={onClose}>
            <XIcon className="text-muted-foreground" />
          </Button>
        </div>
      </div>
    </section>
  );
}

function PlayPause({ ref, isOn, isWaiting, command }: { ref: Ref<HTMLButtonElement>; isOn: boolean; isWaiting: boolean; command: Command }) {
  const { t } = useTranslation();
  const name = t(isOn ? "player.pause" : "player.play");
  return (
    <Button
      ref={ref}
      variant="ghost"
      size="icon"
      className="@max-player:w-7"
      title={t("commands.with_key", { name, key: shortcutLabel(command.keys[0]!) })}
      aria-label={name}
      onClick={command.run}
    >
      {isWaiting ? (
        <Loader2Icon className="size-5 animate-spin text-muted-foreground" />
      ) : isOn ? (
        <PauseIcon className="size-5 fill-current" />
      ) : (
        <PlayIcon className="size-5 fill-current" />
      )}
    </Button>
  );
}

function Skip({ command, name, seconds }: { command: Command; name: string; seconds: number }) {
  return (
    <Button
      variant="ghost"
      size="icon-sm"
      title={name}
      aria-label={name}
      onClick={command.run}
      className="relative text-muted-foreground @max-player:w-6 [&_svg]:size-5.5! [&_svg]:stroke-[1.5]"
    >
      <command.icon />
      <span aria-hidden className="absolute inset-0 grid place-content-center pt-0.5 text-[0.46875rem] font-semibold">{seconds}</span>
    </Button>
  );
}

/** In milliseconds: after the last key, the slider waits this long for another one. */
const SETTLE = 400;

/** The slider with both times. It seeks when it is let go, and until then only the shown time changes. */
function Progress({ player, track }: { player: Player; track: Track }) {
  const { t, i18n } = useTranslation();
  const { second, length } = usePlayerTime(player);
  /** Where the slider is while the user moves it. */
  const [moved, setMoved] = useState<number | null>(null);
  /** What the slider says while it has the focus. Otherwise a screen reader would read out each second. */
  const [said, setSaid] = useState<number | null>(null);
  const isHeld = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const shown = moved ?? second;

  const seek = useStable(() => {
    clearTimeout(timer.current);
    isHeld.current = false;
    if (moved === null) return;
    player.seek(moved);
    setMoved(null);
  });
  useEffect(() => () => clearTimeout(timer.current), []);

  const move = (to: number) => {
    setMoved(to);
    setSaid(to);
    clearTimeout(timer.current);
    if (!isHeld.current) timer.current = setTimeout(seek, SETTLE);
  };

  const max = length ?? 0;
  return (
    <div className="flex h-5 items-center gap-2.5 text-xs text-muted-foreground tabular-nums">
      <span>{clockTime(shown)}</span>
      {max > 0 && (
        <>
          <Slider.Root
            value={[Math.min(shown, max)]}
            max={max}
            step={max > 600 ? 5 : 1}
            onPointerDown={(event) => {
              // The menu of the system takes the end of such a click.
              if (event.button !== 0 || event.ctrlKey) event.preventDefault();
              else isHeld.current = true;
            }}
            onPointerUp={seek}
            onPointerCancel={() => {
              isHeld.current = false;
              setMoved(null);
              setSaid(second);
            }}
            onValueChange={([to]) => move(to!)}
            className="group relative flex h-5 min-w-0 flex-1 touch-none items-center select-none"
          >
            <Slider.Track className="relative h-1 grow overflow-hidden rounded-full bg-foreground/15">
              <Slider.Range className="absolute h-full bg-primary" />
            </Slider.Track>
            <Slider.Thumb
              aria-label={t("player.position")}
              aria-valuenow={said ?? shown}
              aria-valuetext={spokenTime(said ?? shown, i18n.language)}
              onFocus={() => setSaid(shown)}
              onBlur={() => {
                setSaid(null);
                seek();
              }}
              className="block size-3 rounded-full bg-primary outline-none focus-visible:ring-4 focus-visible:ring-ring/40"
            />
          </Slider.Root>
          <span className="@max-player:hidden">{clockTime(max)}</span>
        </>
      )}
      {/* The place of the slider, until the length is known. */}
      {length === null && track.seconds !== null && <span className="h-1 flex-1 rounded-full bg-foreground/15" />}
    </div>
  );
}

function Failure({ text, onRetry, onOpenOriginal }: { text: string; onRetry: () => void; onOpenOriginal: (() => void) | null }) {
  const { t } = useTranslation();
  return (
    // In little room only Play tries again.
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <p role="alert" className="text-pretty text-muted-foreground">{text}</p>
      <div className="flex flex-wrap gap-1.5">
        <Button variant="outline" size="xs" className="@max-player:hidden" onClick={onRetry}>{t("reader.retry")}</Button>
        {onOpenOriginal && <Button variant="outline" size="xs" wraps onClick={onOpenOriginal}>{t("reader.openOriginal")}</Button>}
      </div>
    </div>
  );
}

function Speed({ player }: { player: Player }) {
  const { t, i18n } = useTranslation();
  const [speed, choose] = useSpeed(player);
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  const nameOf = (one: number) => t("player.times", { speed: number.format(one) });
  // One from another version stays in the list.
  const offered = speeds.includes(speed) ? speeds : [...speeds, speed].sort((a, b) => a - b);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          title={t("player.speed")}
          aria-label={t("player.speed_now", { speed: number.format(speed) })}
          className={cn("w-14 px-0 font-normal tabular-nums @max-player:w-10", speed === 1 && "text-muted-foreground")}
        >
          {nameOf(speed)}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="end" className="min-w-24">
        <DropdownMenuRadioGroup value={String(speed)} onValueChange={(value) => choose(Number(value))}>
          {offered.map((one) => <DropdownMenuRadioItem key={one} value={String(one)}>{nameOf(one)}</DropdownMenuRadioItem>)}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
