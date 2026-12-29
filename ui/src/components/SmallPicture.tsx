import { type ComponentProps, type ReactNode, useState } from "react";
import { smallAddress } from "@/api/small";
import { setMissing, useMissing } from "./missing";

/** A small copy that Rust made. It is decoration: the name or the title stands beside it. `children` take the place of one that is missing. */
export function SmallPicture({ file, children, ...props }: {
  file: string | null;
  children?: ReactNode;
} & Omit<ComponentProps<"img">, "src" | "alt">) {
  const missing = useMissing();
  /** What failed here. It counts until all are tried again, also when too many failed to remember this one. */
  const [failed, setFailed] = useState<{ file: string; missing: typeof missing }>();
  if (file === null || missing.has(file) || (failed?.file === file && failed.missing === missing)) return children;
  const onError = () => {
    setMissing(file);
    setFailed({ file, missing });
  };
  return <img decoding="async" draggable={false} {...props} alt="" src={smallAddress(file)} onError={onError} />;
}
