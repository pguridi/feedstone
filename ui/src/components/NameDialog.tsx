import { type ReactNode, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";

/** Asks for a name. `onSave` gets it without the space around it. */
export function NameDialog({ title, initial, save, isOptional = false, description, extra, onSave, onClose, returnFocus }: {
  title: string;
  initial: string;
  /** What the button says that stores it. */
  save: string;
  /** Whether it can be left empty. */
  isOptional?: boolean;
  description?: ReactNode;
  /** One more button, before the others. */
  extra?: { text: string; run: () => void };
  onSave: (name: string) => void;
  onClose: () => void;
  /** Where the focus goes after it. By default to what had it before. */
  returnFocus?: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [text, setText] = useState(initial);
  const name = text.trim();
  const canSave = isOptional || name !== "";

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent
        showCloseButton={false}
        className="sm:max-w-md"
        aria-describedby={undefined}
        onCloseAutoFocus={(event) => {
          if (!returnFocus) return;
          event.preventDefault();
          returnFocus();
        }}
      >
        <DialogTitle className="text-[0.9375rem]">{title}</DialogTitle>
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (!canSave) return;
            onSave(name);
            onClose();
          }}
        >
          <div>
            <label htmlFor={id} className="font-medium">{t("feeds.rename.name")}</label>
            <Input
              id={id}
              dir="auto"
              value={text}
              aria-describedby={description ? `${id}-text` : undefined}
              onChange={(event) => setText(event.target.value)}
              onFocus={(event) => event.target.select()}
              className="mt-2"
            />
            {description && (
              <DialogDescription id={`${id}-text`} className="mt-2 line-clamp-4 wrap-anywhere">{description}</DialogDescription>
            )}
          </div>
          <DialogFooter>
            {extra && (
              <Button
                type="button" variant="ghost" size="sm" className="sm:me-auto sm:-ms-3"
                onClick={() => {
                  extra.run();
                  onClose();
                }}
              >
                {extra.text}
              </Button>
            )}
            <Button type="button" variant="outline" size="sm" onClick={onClose}>{t("feeds.rename.cancel")}</Button>
            <Button type="submit" size="sm" disabled={!canSave}>{save}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
