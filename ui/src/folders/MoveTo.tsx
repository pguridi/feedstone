import { defaultFilter } from "cmdk";
import { useTranslation } from "react-i18next";
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { plain } from "../commands/plain";
import type { Target } from "./nodes";

/** Asks where a folder or a feed should go. */
export function MoveTo({ title, targets, onMove, onClose, returnFocus }: {
  title: string;
  targets: Target[];
  onMove: (folder: string | null) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  const heading = t("folders.move.title", { title });

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent
        showCloseButton={false}
        className="top-[18%] translate-y-0 gap-0 overflow-hidden p-0"
        aria-describedby={undefined}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          returnFocus();
        }}
      >
        <DialogTitle className="truncate px-3 pt-3 pb-1 text-[13px] leading-normal text-muted-foreground">
          <bdi title={heading}>{heading}</bdi>
        </DialogTitle>
        <Command loop filter={(_, search, words) => defaultFilter(plain(words?.join(" ") ?? ""), plain(search))}>
          <CommandInput placeholder={t("folders.move.placeholder")} />
          <CommandList className="max-h-[min(420px,60vh)] p-1.5">
            <CommandEmpty>{t("folders.move.empty")}</CommandEmpty>
            {targets.map((target) => {
              const names = target.id === null
                ? [t("folders.move.top")]
                : target.path.map((name) => name.trim() || t("folders.untitled"));
              return (
                <CommandItem
                  key={target.id}
                  value={target.id ?? "top"}
                  keywords={names}
                  title={names.join(" / ")}
                  className="gap-0"
                  onSelect={() => {
                    onMove(target.id);
                    onClose();
                  }}
                >
                  {names.length > 1 && (
                    // The end of a long path says more than its start, so this part is cut first.
                    <span className="min-w-0 shrink-[99] truncate whitespace-pre text-muted-foreground">
                      {names.slice(0, -1).map((name, index) => <bdi key={index}>{name}{" / "}</bdi>)}
                    </span>
                  )}
                  <bdi className="truncate whitespace-pre">{names.at(-1)}</bdi>
                </CommandItem>
              );
            })}
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}
