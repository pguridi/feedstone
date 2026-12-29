import { useTranslation } from "react-i18next";
import { PickDialog } from "@/components/PickDialog";
import { folderTitle, type Target } from "./nodes";

/** Stands for the top level, which has no ID. */
const TOP = "top";

/** Asks where a folder or a feed should go. */
export function MoveTo({ title, targets, onMove, ...dialog }: {
  title: string;
  targets: Target[];
  onMove: (folder: string | null) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  return (
    <PickDialog
      title={t("folders.move.title", { title })}
      placeholder={t("folders.move.placeholder")}
      empty={t("folders.move.empty")}
      picks={targets.map(({ id, path }) =>
        id === null ? { id: TOP, path: [t("folders.move.top")] } : { id, path: path.map((name) => folderTitle(name, t)) })}
      onPick={(id) => onMove(id === TOP ? null : id)}
      {...dialog}
    />
  );
}
