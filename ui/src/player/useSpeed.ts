import { useEffect, useSyncExternalStore } from "react";
import { useSettings } from "@/settings/context";
import type { Player } from "./player";

/** The speed of the bar. It is read in there, because settings change often and the window must not render each time. */
export function useSpeed(player: Player) {
  const { settings, change } = useSettings();
  const { chosenSpeed } = player;
  const chosen = useSyncExternalStore(chosenSpeed.subscribe, chosenSpeed.get);
  const speed = chosen ?? settings?.playback_speed ?? 1;
  useEffect(() => player.setSpeed(speed), [player, speed]);
  const choose = (next: number) => {
    chosenSpeed.set(next);
    change({ playback_speed: next });
  };
  return [speed, choose] as const;
}
