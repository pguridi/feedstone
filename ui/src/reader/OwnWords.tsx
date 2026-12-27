import type { ComponentProps } from "react";
import { useTranslation } from "react-i18next";

/** The app's words inside an article: in the app's language, and without a say in its direction. */
export function OwnWords(props: ComponentProps<"div">) {
  const { i18n } = useTranslation();
  return <div lang={i18n.language} dir="auto" {...props} />;
}
