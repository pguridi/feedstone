import { type ComponentProps, type ReactNode, useState } from "react";
import { smallAddress } from "@/api/small";
import { isMissing, setMissing, useRound } from "./missing";

/** A small copy that Rust made. It is decoration: the name or the title stands beside it. `children` take the place of one that is missing. */
export function SmallPicture({ file, children, ...props }: {
  file: string | null;
  children?: ReactNode;
} & Omit<ComponentProps<"img">, "src" | "alt">) {
  const round = useRound();
  /** What failed here, and when. Another file can come later, and so can this one. */
  const [failed, setFailed] = useState<{ file: string; round: number }>();
  if (file === null || isMissing(file) || (failed?.file === file && failed.round === round)) return children;
  const onError = () => {
    setMissing(file);
    setFailed({ file, round });
  };
  return <img decoding="async" draggable={false} {...props} alt="" src={smallAddress(file)} onError={onError} />;
}
