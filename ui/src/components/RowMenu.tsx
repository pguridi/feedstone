import { cn } from "cn";
import { EllipsisIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";

/** What a row of the tree says about its menu. The row is the stop for Tab, and not the button. */
export type RowMenuProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Gives the focus back to the row. */
  returnFocus: () => void;
  className?: string;
};

/** The menu of a row, with the button that opens it. `title` is the name of what the row stands for. */
export function RowMenu({ title, width, children, open, onOpenChange, returnFocus, className }: RowMenuProps & {
  title: string;
  width: string;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const name = t("feeds.menu.open", { title });
  return (
    <DropdownMenu open={open} onOpenChange={onOpenChange}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" tabIndex={-1} title={name} aria-label={name} className={cn("text-muted-foreground", className)}>
          <EllipsisIcon />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className={width}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          returnFocus();
        }}
      >
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
