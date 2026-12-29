import type { FeedInfo } from "../api";
import { FeedDetails } from "./FeedDetails";

/** The second line of a feed, for `Tree`. */
export const details = (feed: FeedInfo) => <FeedDetails feed={feed} />;
