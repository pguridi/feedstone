import { cn } from "cn";
import { RssIcon } from "lucide-react";
import type { CSSProperties } from "react";
import { hueOf, letterOf } from "./letter";
import { SmallPicture } from "./SmallPicture";

const sizes = {
  16: "size-4 rounded-[4px] text-[0.625rem]",
  20: "size-5 rounded-[5px] text-xs",
  32: "size-8 rounded-[7px] text-base",
};

/**
 * The icon of a feed or a site, or else the first letter of its `name` in a colour of its own. It
 * stands beside that name, so it is decoration. Its place has its `size`, in pixels, from the start.
 * `spare` is another icon, for when there is no `file` or it is gone.
 */
export function SiteIcon({ file, spare = null, name, size }: {
  file: string | null;
  spare?: string | null;
  name: string;
  size: keyof typeof sizes;
}) {
  const className = cn("shrink-0", sizes[size]);
  const picture = {
    "data-icon": true,
    "aria-hidden": true,
    // White in both themes, so that a dark drawing can be seen. Rust relies on it: `small.rs` gives a white
    // drawing a dark ground. One of 16 pixels does not grow, or it would blur.
    className: cn(className, "bg-white object-scale-down ring-1 ring-foreground/12"),
  };
  return (
    <SmallPicture {...picture} file={file}>
      <SmallPicture {...picture} file={spare}>
        <Letter name={name} className={className} />
      </SmallPicture>
    </SmallPicture>
  );
}

/** Not text, or it would be copied together with an article. */
function Letter({ name, className }: { name: string; className: string }) {
  const letter = letterOf(name);
  return (
    <span
      data-icon
      data-letter={letter ?? ""}
      aria-hidden
      style={{ "--hue": hueOf(name) } as CSSProperties}
      className={cn(
        className,
        "grid place-items-center overflow-hidden leading-none font-semibold",
        letter && "before:content-[attr(data-letter)]",
        "bg-[hsl(var(--hue)_32%_88%)] text-[hsl(var(--hue)_45%_27%)] dark:bg-[hsl(var(--hue)_20%_29%)] dark:text-[hsl(var(--hue)_45%_84%)]",
      )}
    >
      {letter === null && <RssIcon className="size-[1em]" />}
    </span>
  );
}
