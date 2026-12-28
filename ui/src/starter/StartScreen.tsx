import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { ScreenBody } from "@/components/ScreenBody";
import type { FeedInfo } from "../api";
import { AddFeed } from "../feeds/AddFeed";
import { MoveFeeds } from "../feeds/MoveFeeds";
import type { AddingFeed } from "../feeds/useAddFeed";
import type { MovingFeeds } from "../feeds/useMoveFeeds";
import { screenNames } from "../home/screens";
import { FirstRun } from "./FirstRun";
import type { Starting } from "./useStart";

const none: FeedInfo[] = [];

/**
 * Home without feeds: every way to get the first ones. It is gone as soon as there is one, so what
 * was added is told in a message.
 */
export function StartScreen({ adding, moving, starting }: { adding: AddingFeed; moving: MovingFeeds; starting: Starting }) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  return (
    <ScreenBody title={t(screenNames.home)}>
      <AddFeed feeds={none} adding={adding} field={field} isLeaving />
      <FirstRun starting={starting} />
      <MoveFeeds moving={moving} hasFeeds={false} isLeaving />
    </ScreenBody>
  );
}
