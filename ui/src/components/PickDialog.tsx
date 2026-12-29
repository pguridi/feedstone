import { CheckIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { matchName } from "@/components/search";
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";

/** `path` has the names down to it, the last one its own. All of them are found. */
export type Pick = { id: string; path: string[] };

/** Asks for one of many, by name. */
export function PickDialog({ title, placeholder, empty, picks, current, onPick, onClose, returnFocus }: {
  title: string;
  placeholder: string;
  /** Said when nothing fits what was typed. */
  empty: string;
  picks: Pick[];
  /** The ID of the choice in use, when there is one. */
  current?: string;
  onPick: (id: string) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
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
        <DialogTitle className="truncate px-3 pt-3 pb-1 text-[0.8125rem] leading-normal text-muted-foreground">
          <bdi title={title}>{title}</bdi>
        </DialogTitle>
        <Command loop defaultValue={current} filter={(_, search, words) => matchName(words?.join(" ") ?? "", search)}>
          <CommandInput placeholder={placeholder} />
          <CommandList className="max-h-[min(420px,60vh)] p-1.5">
            <CommandEmpty>{empty}</CommandEmpty>
            {picks.map(({ id, path }) => (
              <CommandItem
                key={id}
                value={id}
                keywords={path}
                title={path.join(" / ")}
                className="gap-0"
                onSelect={() => {
                  onPick(id);
                  onClose();
                }}
              >
                {path.length > 1 && (
                  // The end of a long path says more than its start, so this part is cut first.
                  <span className="min-w-0 shrink-[99] truncate whitespace-pre text-muted-foreground">
                    {path.slice(0, -1).map((name, index) => <bdi key={index}>{name}{" / "}</bdi>)}
                  </span>
                )}
                <bdi className="truncate whitespace-pre">{path.at(-1)}</bdi>
                {id === current && (
                  <>
                    <CheckIcon aria-hidden className="ms-auto" />
                    <span className="sr-only">{t("feeds.topic.current")}</span>
                  </>
                )}
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}
