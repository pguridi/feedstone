import { PauseIcon, PlayIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useHeard, usePlayerState } from "./context";
import type { Player } from "./player";
import { soundName } from "./soundName";
import { clockTime, roughTime } from "./time";
import type { Track } from "./tracks";

/** Plays something of an article in the bar. `position` is where the user left it, as the article knows it. */
export function PlayButton({ player, track, position = 0 }: { player: Player; track: Track; position?: number }) {
  const { t, i18n } = useTranslation();
  const { isOn } = usePlayerState(player);
  const heard = useHeard(player, track.articleId);
  const isPlaying = isOn && player.isCurrent(track);
  const from = track.item === "episode" ? (heard ?? position) : 0;
  const label = isPlaying ? t("player.pause") : from > 0 ? t("player.continue", { time: clockTime(from) }) : t("player.play");
  const sound = soundName(track, t);
  const length = !isPlaying && from === 0 && track.seconds !== null && roughTime(track.seconds, i18n.language);
  const Icon = isPlaying ? PauseIcon : PlayIcon;
  return (
    <Button
      variant="outline"
      size="sm"
      wraps
      // The length goes below the name where both do not fit.
      className={length ? "flex-wrap gap-y-0" : undefined}
      aria-label={sound ? t("player.which", { label, sound }) : undefined}
      onClick={() => (isPlaying ? player.pause() : player.play(track, from))}
    >
      <Icon aria-hidden className="fill-current @max-narrow:hidden" />
      {label}
      {length && (
        <>
          {" "}
          <span className="font-normal text-muted-foreground">{length}</span>
        </>
      )}
    </Button>
  );
}
