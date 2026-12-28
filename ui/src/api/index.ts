import { isTauri } from "@tauri-apps/api/core";
import { sampleApi } from "./sample";
import { tauriApi } from "./tauri";
import type { ArticleView, FeedInfo, Home, Page, Settings, UpdateInfo } from "./types";

export type * from "./types";
export { readerLimits } from "./types";

/** Everything the UI can ask for. A call that fails rejects with an `ErrorCode`. */
export interface Api {
  /** The cursor pages `rest`, 100 at a time. */
  home(cursor: string | null): Promise<Home>;
  saved(cursor: string | null): Promise<Page>;
  morePriority(): Promise<Home>;
  /**
   * Marks it read, and loads the full page when only an excerpt is stored. `asked` is whether the
   * user opened it. After a change it is false, and then a page that failed is not loaded again.
   */
  openArticle(id: string, asked: boolean): Promise<ArticleView>;
  setDone(id: string, done: boolean): Promise<void>;
  setSaved(id: string, saved: boolean): Promise<void>;
  openOriginal(id: string): Promise<void>;
  /** `link` is a position in `ArticleView.links`, and `url` the address there. Both must match. */
  openLink(articleId: string, link: number, url: string): Promise<void>;
  feeds(): Promise<FeedInfo[]>;
  addFeed(link: string): Promise<FeedInfo>;
  /** Saved articles stay. */
  removeFeed(id: string): Promise<void>;
  /** Brings back a removed feed as it was. Succeeds for one that is present. */
  restoreFeed(id: string): Promise<void>;
  setFeedImportant(id: string, important: boolean): Promise<void>;
  refresh(): Promise<void>;
  settings(): Promise<Settings>;
  /** Returns what was stored, with reader values brought within their limits. */
  saveSettings(settings: Settings): Promise<Settings>;
  updateInfo(): Promise<UpdateInfo>;
  /** Also downloads what it finds. This and the restart reject with an `UpdateError`. */
  checkForUpdates(): Promise<UpdateInfo>;
  /** Ends the app and starts the new version, so it answers only when it fails. */
  restartToUpdate(): Promise<void>;
  /** Each of these returns a function that stops listening. */
  onArticlesChanged(callback: () => void): () => void;
  /** An update became ready, or is no longer offered. */
  onUpdateChanged(callback: () => void): () => void;
  /** The user chose "Check for updates" in the menu of the system. */
  onCheckUpdatesChosen(callback: () => void): () => void;
}

/** The real one inside the app, sample data in a browser. */
export function getApi(): Api {
  return isTauri() ? tauriApi : sampleApi;
}
