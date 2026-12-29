import { cn } from "cn";
import { type SyntheticEvent, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Inline } from "@/api";
import { OwnWords } from "../OwnWords";
import { imageAddress } from "./address";
import { useArticle, useDirection } from "./context";
import { Texts } from "./Inlines";

/** Its own size, but not wider than the text, nor higher than the window below the toolbar. */
const shapeOf = ({ naturalWidth: width, naturalHeight: height }: HTMLImageElement) => ({
  aspectRatio: `${width} / ${height}`,
  width: `min(100%, ${width}px, (100vh - 3.5rem) * ${width / height})`,
});

/** A frame of 3 by 2 until the image is there, or for good when it is missing. */
export function Picture({ src, alt, caption }: { src: string; alt: string; caption: Inline[] }) {
  const { id, version, images, keepPlace } = useArticle();
  /** The address that failed. After a change of the article, the image can have another one. */
  const [failed, setFailed] = useState<string>();
  const [shape, setShape] = useState<ReturnType<typeof shapeOf>>();
  const position = images.get(src);
  const address = position === undefined ? undefined : imageAddress(id, position, src, version);

  const onLoad = ({ currentTarget }: SyntheticEvent<HTMLImageElement>) => {
    if (currentTarget.naturalHeight === 0) return;
    keepPlace(currentTarget.parentElement!, () => setShape(shapeOf(currentTarget)));
  };
  return (
    <figure>
      <div
        style={shape}
        className={cn("mx-auto flex items-center justify-center overflow-hidden rounded-lg", !shape && "aspect-3/2 bg-muted")}
      >
        {address !== undefined && failed !== address ? (
          <img
            // Before `src`, or Safari loads it at once.
            loading="lazy"
            decoding="async"
            src={address}
            alt={alt}
            className="size-full object-scale-down"
            onLoad={onLoad}
            onError={() => setFailed(address)}
          />
        ) : (
          <Missing alt={alt} />
        )}
      </div>
      {caption.length > 0 && (
        <Texts as="figcaption" text={caption} className="mt-[0.7em] text-[0.8em] leading-normal text-muted-foreground" />
      )}
    </figure>
  );
}

function Missing({ alt }: { alt: string }) {
  const { t } = useTranslation();
  const direction = useDirection({ Text: alt });
  const className = "line-clamp-6 px-[2em] text-center text-[0.8em] text-muted-foreground";
  if (alt) return <div dir={direction} className={className}>{alt}</div>;
  return <OwnWords className={className}>{t("reader.imageMissing")}</OwnWords>;
}
