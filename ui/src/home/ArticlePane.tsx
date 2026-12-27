import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { Commands } from "../commands/commands";
import { shortcutLabel } from "../keyboard/shortcuts";
import type { LayoutProps } from "../layouts/types";
import type en from "../locales/en.json";

function ActionButton({ id, commands }: { id: keyof typeof en.commands.buttons; commands: Commands }) {
  const { icon: Icon, keys, enabled, pressed, run } = commands[id];
  const { t } = useTranslation();
  const name = t(`commands.buttons.${id}`);
  return (
    <Button
      variant="ghost"
      size="sm"
      className="font-normal"
      disabled={!enabled}
      aria-pressed={pressed}
      title={t("commands.with_key", { name, key: shortcutLabel(keys[0]!) })}
      onClick={run}
    >
      <Icon className={pressed ? "fill-primary text-primary" : "text-muted-foreground"} />
      {name}
    </Button>
  );
}

/** The open article, scrolling on its own. It takes the focus, so that Space and the arrows scroll it. */
export function ArticlePane({ selection, commands, Reader, onBack }: Omit<LayoutProps, "list"> & {
  onBack?: () => void;
}) {
  const pane = useRef<HTMLDivElement>(null);
  const { openId, focus } = selection;

  useEffect(() => {
    if (focus.on === "reader") pane.current?.focus({ preventScroll: true });
  }, [focus]);
  useEffect(() => {
    if (pane.current) pane.current.scrollTop = 0;
  }, [openId]);

  return (
    <div ref={pane} tabIndex={-1} className="h-full overflow-auto outline-none">
      {openId && (
        <Reader
          articleId={openId}
          onBack={onBack}
          actions={
            <>
              <ActionButton id="save" commands={commands} />
              <ActionButton id="original" commands={commands} />
              <ActionButton id="done" commands={commands} />
            </>
          }
        />
      )}
    </div>
  );
}
