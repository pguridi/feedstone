import { useTranslation } from "react-i18next";
import { NameDialog } from "@/components/NameDialog";
import type { FeedInfo } from "../api";
import { nameOf } from "./name";

/** Asks for the name of a feed. `onRename` gets `null` for the feed's own. */
export function RenameFeed({ feed, onRename, onClose, returnFocus }: {
  feed: FeedInfo;
  onRename: (name: string | null) => void;
  onClose: () => void;
  returnFocus: () => void;
}) {
  const { t } = useTranslation();
  const rename = (name: string | null) => {
    if (name === null ? feed.named : name !== feed.title) onRename(name);
  };
  return (
    <NameDialog
      title={t("feeds.rename.title")}
      initial={feed.title}
      save={t("feeds.rename.save")}
      isOptional
      description={feed.named && t("feeds.rename.own", { title: nameOf({ ...feed, title: feed.ownTitle }, t) })}
      extra={feed.named ? { text: t("feeds.rename.use_own"), run: () => rename(null) } : undefined}
      onSave={(name) => rename(name || null)}
      onClose={onClose}
      returnFocus={returnFocus}
    />
  );
}
