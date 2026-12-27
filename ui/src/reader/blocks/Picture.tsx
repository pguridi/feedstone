import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { Inline } from "@/api";
import { OwnWords } from "../OwnWords";
import { useArticle } from "./context";
import { Inlines } from "./Inlines";

/** The frame has the same size before, during and after loading, so the text never jumps. */
export function Picture({ src, alt, caption }: { src: string; alt: string; caption: Inline[] }) {
  const { id, images } = useArticle();
  const [failed, setFailed] = useState(false);
  const image = images.get(src);
  return (
    <figure>
      <div className="flex aspect-3/2 items-center justify-center overflow-hidden rounded-lg bg-muted">
        {image !== undefined && !failed ? (
          <img
            // Before `src`, or Safari loads it at once.
            loading="lazy"
            decoding="async"
            src={`feedstone-image://localhost/${encodeURIComponent(id)}/${image}`}
            alt={alt}
            className="size-full object-scale-down"
            onError={() => setFailed(true)}
          />
        ) : (
          <div className="line-clamp-6 px-[2em] text-center text-[0.8em] text-muted-foreground">
            {alt || <Missing />}
          </div>
        )}
      </div>
      {caption.length > 0 && (
        <figcaption className="mt-[0.7em] text-[0.8em] leading-normal text-muted-foreground">
          <Inlines text={caption} />
        </figcaption>
      )}
    </figure>
  );
}

function Missing() {
  const { t } = useTranslation();
  return <OwnWords>{t("reader.imageMissing")}</OwnWords>;
}
