import type { HTMLAttributes } from "react";
import { useTranslation } from "react-i18next";

/** The app's words inside an article: in the app's language, and without a say in its direction. */
export function OwnWords({ as: Tag = "div", ...props }: HTMLAttributes<HTMLElement> & { as?: "div" | "bdi" }) {
  const { i18n } = useTranslation();
  return <Tag lang={i18n.language} dir="auto" {...props} />;
}
