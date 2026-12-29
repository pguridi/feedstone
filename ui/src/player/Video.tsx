import { cn } from "cn";
import { PlayIcon } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { OpenOriginal } from "@/reader/blocks/Blocks";
import { OwnWords } from "@/reader/OwnWords";
import type { DeckState } from "./deck";
import { failureKey } from "./failures";
import type { Player } from "./player";
import type { Track } from "./tracks";

type Props = { player: Player; track: Track };

/** A video in its place in the article. Nothing of it is loaded before the user presses Play. */
export function Video({ row, ...props }: Props & { row: (action: ReactNode) => ReactNode }) {
  const { t } = useTranslation();
  const [isOpen, setOpen] = useState(false);
  if (isOpen) return <Screen {...props} />;
  return row(
    <Button variant="outline" size="sm" wraps onClick={() => setOpen(true)}>
      <PlayIcon aria-hidden className="fill-current @max-narrow:hidden" />
      {t("player.play")}
    </Button>,
  );
}

function Screen({ player, track }: Props) {
  const { t } = useTranslation();
  const element = useRef<HTMLVideoElement>(null);
  const opened = useRef<ReturnType<Player["openVideo"]>>(undefined);
  /** The article can be loaded again while it plays. */
  const [first] = useState(track);
  const [failure, setFailure] = useState<DeckState["failure"]>(null);

  useEffect(() => {
    const video = player.openVideo(element.current!, first, (state) => setFailure(state.failure));
    opened.current = video;
    // The button that had the focus is gone.
    element.current!.focus({ preventScroll: true });
    return video.leave;
  }, [player, first]);

  // "Try again" is gone, and it had the focus.
  useEffect(() => {
    if (failure === null && document.activeElement === document.body) element.current!.focus({ preventScroll: true });
  }, [failure]);

  return (
    <div className="relative aspect-video min-h-44 w-full overflow-hidden rounded-lg border bg-muted">
      <video
        ref={element}
        controls={failure === null}
        playsInline
        disableRemotePlayback
        tabIndex={0}
        aria-label={t("reader.video")}
        className={cn("size-full object-contain", failure === null ? "bg-black" : "invisible")}
      />
      {failure !== null && (
        <OwnWords className="absolute inset-0 grid place-content-center justify-items-center gap-3 overflow-y-auto bg-muted p-4 text-center font-sans text-sm leading-normal">
          <p role="alert" className="max-w-[44ch] text-pretty">{t(failureKey(failure))}</p>
          <div className="flex flex-wrap justify-center gap-2">
            <Button variant="outline" size="sm" wraps onClick={() => opened.current?.retry()}>{t("reader.retry")}</Button>
            <OpenOriginal />
          </div>
        </OwnWords>
      )}
    </div>
  );
}
