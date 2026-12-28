import type { TFunction } from "i18next";
import type { Track } from "./tracks";

/** What tells a sound in the text from the episode of its article, and from the others. Null for an episode. */
export function soundName({ place }: Track, t: TFunction): string | null {
  if (place === null) return null;
  return place === "only" ? t("player.in_text") : t("player.in_text_number", { number: place });
}
