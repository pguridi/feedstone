import { createContext, useContext, useSyncExternalStore } from "react";
import type { Player } from "./player";

/** Null where nothing can be played. */
export const PlayerContext = createContext<Player | null>(null);

export const useMaybePlayer = () => useContext(PlayerContext);

export const usePlayerState = ({ state }: Player) => useSyncExternalStore(state.subscribe, state.get);
/** What the bar shows, without what changes while it plays. */
export const usePlayerTrack = ({ state }: Player) => useSyncExternalStore(state.subscribe, () => state.get().track);
export const usePlayerTime = ({ time }: Player) => useSyncExternalStore(time.subscribe, time.get);
/** The second where an episode was left since the app started, if it was. */
export const useHeard = ({ heard }: Player, articleId: string) =>
  useSyncExternalStore(heard.subscribe, () => heard.get().get(articleId));
