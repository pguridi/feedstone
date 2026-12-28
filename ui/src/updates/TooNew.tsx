import { useTranslation } from "react-i18next";
import { Message } from "../home/Message";
import { UpdateStatus } from "./UpdateStatus";

/** Instead of the whole window, when a newer version of the app has used the data. */
export function TooNew() {
  const { t } = useTranslation();
  return (
    <main className="h-screen">
      <Message title={t("too_new.title")} text={t("too_new.text")} isAlert>
        <UpdateStatus />
      </Message>
    </main>
  );
}
