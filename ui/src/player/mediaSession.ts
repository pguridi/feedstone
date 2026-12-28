import type { Player } from "./player";

/** In seconds. */
export const BACK = 15;
export const FORWARD = 30;

/** Shows a title to the media keys and the system, which then control the bar. Null shows nothing. */
export function showInSession(player: Player, shown: { title: string; site: string; isOn: boolean } | null) {
  if (!("mediaSession" in navigator) || typeof MediaMetadata === "undefined") return;
  const { mediaSession } = navigator;
  mediaSession.metadata = shown && new MediaMetadata({ title: shown.title, artist: shown.site });
  mediaSession.playbackState = !shown ? "none" : shown.isOn ? "playing" : "paused";
  const actions: Partial<Record<MediaSessionAction, () => void>> = {
    play: player.resume,
    pause: player.pause,
    seekbackward: () => player.skip(-BACK),
    seekforward: () => player.skip(FORWARD),
  };
  for (const [action, run] of Object.entries(actions) as [MediaSessionAction, () => void][]) {
    try {
      mediaSession.setActionHandler(action, shown && run);
    } catch {
      // Not every system knows every key.
    }
  }
}
