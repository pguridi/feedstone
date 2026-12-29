import { type ComponentProps, type ReactNode, useState } from "react";
import { smallAddress } from "@/api/small";

/** A small copy that Rust made. It is decoration: the name or the title stands beside it. `children` take the place of one that is missing. */
export function SmallPicture({ file, children, ...props }: {
  file: string | null;
  children?: ReactNode;
} & Omit<ComponentProps<"img">, "src" | "alt">) {
  /** The file that failed. Another one can come later. */
  const [failed, setFailed] = useState<string>();
  if (file === null || file === failed) return children;
  return <img decoding="async" draggable={false} {...props} alt="" src={smallAddress(file)} onError={() => setFailed(file)} />;
}
