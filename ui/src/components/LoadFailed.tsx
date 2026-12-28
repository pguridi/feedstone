import { Loader2Icon } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ignoreHeldKey } from "../keyboard/ignoreHeldKey";

/**
 * Takes the place of what could not be loaded. `onRetry` resolves when the new try has ended. A quiet
 * one is for a small part of a screen.
 */
export function LoadFailed({ text, isQuiet = false, onRetry }: { text: string; isQuiet?: boolean; onRetry: () => Promise<void> }) {
  const { t } = useTranslation();
  const [retry, setRetry] = useState<"none" | "running" | "failed">("none");
  const isRunning = retry === "running";

  async function run() {
    if (isRunning) return;
    setRetry("running");
    await onRetry();
    // Still here, so there is nothing else to show.
    setRetry("failed");
  }

  return (
    <div role="alert" className="flex flex-col items-start gap-3">
      <p className="text-pretty">{text}</p>
      {/* It keeps the focus while it is busy, so it is not `disabled`. */}
      <Button
        size="sm" variant={isQuiet ? "outline" : "default"} aria-disabled={isRunning} className="aria-disabled:opacity-50"
        onClick={() => void run()} onKeyDown={ignoreHeldKey}
      >
        {isRunning && <Loader2Icon aria-hidden className="animate-spin" />}
        {t("home.try_again")}
      </Button>
      {retry === "failed" && <p className="animate-in text-destructive duration-500 fade-in-0">{t("home.failed_again")}</p>}
    </div>
  );
}
