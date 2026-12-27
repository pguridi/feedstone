import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

/** Takes the place of what could not be loaded. */
export function LoadFailed({ text, onRetry }: { text: string; onRetry: () => void }) {
  const { t } = useTranslation();
  return (
    <div role="alert" className="flex flex-col items-start gap-3">
      <p className="text-pretty">{text}</p>
      <Button size="sm" onClick={onRetry}>{t("home.try_again")}</Button>
    </div>
  );
}
