import { defaultFilter } from "cmdk";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import {
  Command as CommandBox, CommandEmpty, CommandInput, CommandItem, CommandList, CommandShortcut,
} from "@/components/ui/command";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { shortcutLabel } from "../keyboard/shortcuts";
import type { Command, Commands } from "./commands";

/** Without accents, so that "inicio" finds "Início". */
const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "");

/** Every action by name. */
export function CommandMenu({ commands, open, onOpenChange }: {
  commands: Commands;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const chosen = useRef<Command>(undefined);
  /** What had the focus before, which nothing else remembers. */
  const opener = useRef<Element>(null);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        className="top-[18%] translate-y-0 gap-0 overflow-hidden p-0 data-[state=closed]:animate-none"
        onOpenAutoFocus={() => {
          opener.current = document.activeElement;
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (opener.current instanceof HTMLElement) opener.current.focus({ preventScroll: true });
          opener.current = null;
          // The action may move the focus again.
          const command = chosen.current;
          chosen.current = undefined;
          if (command) queueMicrotask(command.run);
        }}
      >
        <DialogTitle className="sr-only">{t("commands.title")}</DialogTitle>
        <DialogDescription className="sr-only">{t("commands.description")}</DialogDescription>
        <CommandBox loop filter={(name, search) => defaultFilter(plain(name), plain(search))}>
          <CommandInput placeholder={t("commands.placeholder")} />
          <CommandList className="max-h-[min(420px,60vh)] p-1.5">
            <CommandEmpty>{t("commands.empty")}</CommandEmpty>
            {Object.values(commands).map((command) => {
              const { id, icon: Icon, keys, enabled } = command;
              const name = t(`commands.names.${id}`);
              return (
                <CommandItem
                  key={id}
                  value={name}
                  disabled={!enabled}
                  className="gap-3 py-2"
                  onSelect={() => {
                    chosen.current = command;
                    onOpenChange(false);
                  }}
                >
                  <Icon />
                  <span className="truncate">{name}</span>
                  {keys[0] && <CommandShortcut className="tracking-normal">{shortcutLabel(keys[0])}</CommandShortcut>}
                </CommandItem>
              );
            })}
          </CommandList>
        </CommandBox>
      </DialogContent>
    </Dialog>
  );
}
