import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useApi } from "@/api/context";
import { articleName } from "@/home/name";
import { usePlayerTrack } from "./context";
import { showInSession } from "./mediaSession";
import { createPlayer } from "./player";
import { soundName } from "./soundName";

/** The one player of the app, for as long as the window is there. */
export function usePlayer() {
  const api = useApi();
  const { t } = useTranslation();
  const [player] = useState(() => createPlayer(api));
  const track = usePlayerTrack(player);

  useEffect(() => {
    player.report();
    window.addEventListener("pagehide", player.keep);
    const stop = api.onPauseChosen(player.pause);
    return () => {
      stop();
      window.removeEventListener("pagehide", player.keep);
      player.close();
    };
  }, [api, player]);

  useEffect(() => {
    const show = () => {
      const { track, isOn, isNewest } = player.state.get();
      // While a video plays, the keys belong to it.
      if (!track || !isNewest) return showInSession(player, null);
      const site = [soundName(track, t), track.site].filter(Boolean).join(" · ");
      showInSession(player, { title: articleName(track.title, t), site, isOn });
    };
    show();
    const stop = player.state.subscribe(show);
    return () => {
      stop();
      showInSession(player, null);
    };
  }, [player, t]);

  return { player, track };
}
