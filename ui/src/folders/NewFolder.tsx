import { useTranslation } from "react-i18next";
import { NameDialog } from "@/components/NameDialog";
import type { TreeSource } from "./Tree";

/** Asks for the name of a new folder, at the top level when `parent` is null. */
export function NewFolder({ source: { folders, orSay }, parent, ...dialog }: {
  source: TreeSource;
  parent: string | null;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  return (
    <NameDialog
      title={t("folders.new")} initial="" save={t("folders.create")}
      onSave={(name) => orSay(folders.create(parent, name))} {...dialog}
    />
  );
}
