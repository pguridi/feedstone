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
  // The name says the state, so there is no `aria-pressed`: both together would be heard as "Saved, pressed".
  const name = pressed ? t("home.saved") : t(`commands.buttons.${id}`);
  const hint = pressed ? t("commands.unsave") : name;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="font-normal"
      disabled={!enabled}
      title={t("commands.with_key", { name: hint, key: shortcutLabel(keys[0]!) })}
      onClick={run}
    >
      <Icon className={pressed ? "fill-primary text-primary" : "text-muted-foreground"} />
      {/* As in the sidebar, only the icon stays where there is little room. */}
      <span className="@max-[16rem]:sr-only">{name}</span>
    </Button>
  );
}

/**
 * The open article. The reader fills this and scrolls by itself. The element that scrolls is its
 * first one and takes the focus, so that Space and the arrows scroll it.
 */
export function ArticlePane({ selection, commands, Reader, onBack }: Omit<LayoutProps, "list"> & {
  onBack?: () => void;
}) {
  const pane = useRef<HTMLDivElement>(null);
  const { openId, focus } = selection;

  useEffect(() => {
    if (focus.on !== "reader") return;
    (pane.current?.firstElementChild as HTMLElement | null)?.focus({ preventScroll: true });
  }, [focus]);

  return (
    <div ref={pane} className="h-full">
      {openId && (
        <Reader
          articleId={openId}
          onBack={onBack}
          onOtherText={selection.setOtherText}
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
