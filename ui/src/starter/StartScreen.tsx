import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ScreenBody } from "@/components/ScreenBody";
import type { FeedInfo } from "../api";
import { AddFeed } from "../feeds/AddFeed";
import { MoveFeeds } from "../feeds/MoveFeeds";
import type { AddingFeed } from "../feeds/useAddFeed";
import { screenNames } from "../home/screens";
import { FirstRun } from "./FirstRun";

const none: FeedInfo[] = [];

/**
 * Home without feeds: every way to get the first ones. It is gone as soon as there is one, so what
 * was added is told in a message.
 */
export function StartScreen({ adding, onStarted }: { adding: AddingFeed; onStarted: () => void }) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  return (
    <ScreenBody title={t(screenNames.home)}>
      <AddFeed feeds={none} adding={adding} field={field} isLeaving />
      <FirstRun onStarted={onStarted} />
      <MoveFeeds
        hasFeeds={false}
        onImported={(text) => {
          toast.success(text);
          onStarted();
        }}
      />
    </ScreenBody>
  );
}
