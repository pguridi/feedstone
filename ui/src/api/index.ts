import { isTauri } from "@tauri-apps/api/core";
import { sampleApi } from "./sample";
import { tauriApi } from "./tauri";
import type {
  AiJobKind, AiLimit, AiModels, AiProvider, AiStatus, ArticleView, CardPictures, Catalogue, Comparison, Connecting, DoneAll, ErrorCode, ExportReport, FeedInfo, FeedTopic, FirstChoice, FirstSync, Home, ImportReport, Interval, ListId, ListPage,
  LookEntry, Page, Podcast, Replaced, Replacement, SearchPage, ServerFeeds, Settings, SyncStatus, TakenFeeds, Topics, TreeNode, Unread, UpdateInfo, VersionInfo,
} from "./types";

export type * from "./types";
export { readerLimits, speedLimits } from "./types";

/** Everything the UI can ask for. A call that fails rejects with an `ErrorCode`. */
export interface Api {
  /**
   * The cursor pages `rest`, 100 at a time. `isBehind` is whether the user does not see it: then it gives away no
   * places in Priority, so that topics can be chosen one by one.
   */
  home(cursor: string | null, isBehind?: boolean): Promise<Home>;
  saved(cursor: string | null): Promise<Page>;
  morePriority(): Promise<Home>;
  /**
   * Marks it read, and loads the full page when only an excerpt is stored. `asked` is whether the
   * user opened it. After a change it is false, and then a page that failed is not loaded again.
   */
  openArticle(id: string, asked: boolean): Promise<ArticleView>;
  /** The history of what it shows, the newest first. Empty when there is only one text. */
  articleVersions(id: string): Promise<VersionInfo[]>;
  /**
   * An earlier text, or one that waits, and marks that text as read. `not_found` for any that is not in
   * `articleVersions` with an ID. Sources, `saved`, `done` and `url` are those of the article now. It has
   * no sound, comment or history.
   */
  openVersion(id: string, version: string): Promise<ArticleView>;
  /**
   * What changed from one text to another. `null` is the shown one. Only the last call counts: one that
   * still runs then rejects with `unknown`.
   */
  compareVersions(id: string, from: string | null, to: string | null): Promise<Comparison>;
  /** The text that waits takes the place of the shown one. Does nothing when none waits. */
  showNewest(id: string): Promise<void>;
  setDone(id: string, done: boolean): Promise<void>;
  setSaved(id: string, saved: boolean): Promise<void>;
  openOriginal(id: string): Promise<void>;
  /**
   * `link` is a position in `ArticleView.links`, and `url` the address there. Both must match. `version` is
   * that of the view.
   */
  openLink(articleId: string, link: number, url: string, version?: string | null): Promise<void>;
  feeds(): Promise<FeedInfo[]>;
  addFeed(link: string): Promise<FeedInfo>;
  /** Saved articles stay. */
  removeFeed(id: string): Promise<void>;
  /** Brings back a removed feed as it was. Succeeds for one that is present. */
  restoreFeed(id: string): Promise<void>;
  setFeedImportant(id: string, important: boolean): Promise<void>;
  setFeedPrivate(id: string, isPrivate: boolean): Promise<void>;
  setFeedFullPage(id: string, fullPage: boolean): Promise<void>;
  /** `null` is as the app does. */
  setFeedInterval(id: string, interval: Interval | null): Promise<void>;
  /** `not_allowed` for a topic that is not of the list. */
  setFeedTopic(id: string, topic: FeedTopic): Promise<void>;
  /** The list of topics, with what the user chose from it. */
  topics(): Promise<Topics>;
  /** Chooses these and no others. `not_allowed` when one is not of the list. */
  setTopics(ids: string[]): Promise<void>;
  /** `null` is the feed's own title. */
  renameFeed(id: string, name: string | null): Promise<void>;
  /** Asks in a dialog of the system. `null` when the user refuses, and `too_soon` right after that. */
  allowPrivateFeed(link: string): Promise<FeedInfo | null>;
  unread(): Promise<Unread>;
  /** Also finds what is done. */
  search(query: string, cursor: string | null): Promise<SearchPage>;
  findPodcasts(text: string): Promise<Podcast[]>;
  /** Asks nobody. Feeds that stopped on this computer are left out. */
  catalogue(): Promise<Catalogue>;
  /** Answers with how many feeds are new. Unknown IDs are left out. `removeFeed` is the way back. */
  followCatalogue(ids: string[]): Promise<number>;
  /** The newest titles of a feed of the catalogue, at most 5. Asks its site, so only after a click. */
  lookAtCatalogue(id: string): Promise<LookEntry[]>;
  /**
   * Asks a stopped feed now. It rejects with `other_feed` when nothing in it is known from before,
   * unless the user accepts that.
   */
  retryFeed(id: string, accept: boolean): Promise<FeedInfo>;
  /** Asks the site of a stopped feed for another one. `null` when it names none. */
  findReplacement(id: string): Promise<Replacement | null>;
  /**
   * Follows another feed in the place of a stopped one. `link` must be from `Stopped.replacement` or
   * `findReplacement`.
   */
  replaceFeed(id: string, link: string): Promise<Replaced>;
  /**
   * Takes back `replaceFeed` for this old feed in one step, as long as the app runs. What the user did
   * since then stays. Can be repeated when it fails.
   */
  undoReplace(id: string): Promise<void>;
  /** This and the export ask for a file in a dialog of the system. `null` when it is cancelled. */
  importFeeds(): Promise<ImportReport | null>;
  exportFeeds(includePrivate: boolean): Promise<ExportReport | null>;
  /** `source` is a position in `ArticleView.sources`, and `url` its discussion. Both must match. */
  openDiscussion(articleId: string, source: number, url: string): Promise<void>;
  /** All folders and feeds, in their order. */
  folders(): Promise<TreeNode[]>;
  /** `parent` is `null` for the top level. Answers with the ID. */
  createFolder(parent: string | null, name: string): Promise<string>;
  renameFolder(id: string, name: string): Promise<void>;
  /** Moves a folder, or a feed by the `id` of its place, before another in `folder` or to its end. */
  moveNode(id: string, folder: string | null, before: string | null): Promise<void>;
  /** Takes a feed out of one folder. `not_allowed` for its last place. */
  removePlace(id: string): Promise<void>;
  /** What it held moves one level up. */
  removeFolder(id: string): Promise<void>;
  /** `not_found` after the app was closed. */
  restoreFolder(id: string): Promise<void>;
  articlesIn(list: ListId, cursor: string | null): Promise<ListPage>;
  /**
   * `moment` is that of the list as the user sees it: what came later stays. `null` marks all that
   * the list has now.
   */
  doneAll(list: ListId, moment: string | null): Promise<DoneAll>;
  /** `at` is what `doneAll` answered. */
  undoDoneAll(at: string): Promise<void>;
  refresh(): Promise<void>;
  settings(): Promise<Settings>;
  /** Returns what was stored, with reader values brought within their limits. */
  saveSettings(settings: Settings): Promise<Settings>;
  updateInfo(): Promise<UpdateInfo>;
  /** Also downloads what it finds. This and the restart reject with an `UpdateError`. */
  checkForUpdates(): Promise<UpdateInfo>;
  /** Ends the app and starts the new version, so it answers only when it fails. */
  restartToUpdate(): Promise<void>;
  /** How far the episode of an article was heard. Of a fraction, only the whole seconds count. */
  savePosition(articleId: string, seconds: number): Promise<void>;
  /** The same, but only in memory until the app ends, so that it can be told each second. */
  notePosition(articleId: string, seconds: number): Promise<void>;
  /** `item` is "episode" or a position in `ArticleView.media`. `null` when nothing is wrong. */
  mediaProblem(articleId: string, item: string, hash: string): Promise<ErrorCode | null>;
  /** For "Pause" in the menu of the icon. */
  setPlaying(playing: boolean): Promise<void>;
  launchAtLogin(): Promise<boolean>;
  /** Answers with what is true now. */
  setLaunchAtLogin(on: boolean): Promise<boolean>;
  /**
   * Ends the load with this number and all before it, and frees what the player loaded. Does nothing
   * when there is a newer one. The number is one from `nextMediaLoad`.
   */
  closeMedia(load: number): Promise<void>;
  /**
   * The number for a new source of a player, higher than all before, also after the page was loaded
   * anew. Any other number is refused, so the UI never makes one itself.
   */
  nextMediaLoad(): Promise<number>;
  /**
   * What cards show now, for `onPicturesChanged`. Left out is what is no card any more. Put an answer only
   * into a card with the same `site`: with another one the list is loaded again anyway, and the icon of one
   * site must never stand beside the name of another.
   */
  pictures(articleIds: string[]): Promise<CardPictures[]>;
  /**
   * The same for the cards on the screen that lack a thumbnail, from top to bottom. The user looks at them, so
   * Rust fetches what it may, before all else, and `onInViewChanged` tells of it. Each call replaces the one
   * before: what it does not name has left the screen. Call it when the user rests, not for each card that
   * flies by. Rust takes 50 cards of one call, and has a limit for each minute and each day.
   */
  picturesInView(articleIds: string[]): Promise<CardPictures[]>;
  /** The commands of the sync reject with a `SyncError`. The stable app refuses them with `not_allowed`. */
  syncStatus(): Promise<SyncStatus>;
  /**
   * Asks in a dialog of the system before the password goes anywhere. `null` when the user refuses, or
   * connects or disconnects again meanwhile.
   */
  connectServer(address: string, name: string, password: string): Promise<Connecting | null>;
  /** The server is forgotten also when this rejects: then its password may be left. */
  disconnectServer(): Promise<void>;
  /**
   * The commands of the AI reject with an `AiErrorCode`, and only a local build offers them: the others refuse with
   * `not_allowed`. What lets an AI do more asks in a dialog of the system. Those that resolve to a boolean give
   * false when the user refuses there, or changed the same thing meanwhile.
   */
  aiStatus(): Promise<AiStatus>;
  /**
   * Asks before the key goes anywhere. `address` is only for "own", where the key can be `null`; `replaces` is the ID
   * of an own connection that this one takes the place of, whose key is deleted then. `null` when the user refuses, or
   * connects or disconnects again meanwhile.
   */
  connectAi(
    provider: AiProvider, key: string | null, address?: string | null, replaces?: string | null,
  ): Promise<Connecting | null>;
  /** The AI is disconnected also when this rejects: then its key may be left. */
  disconnectAi(id: string): Promise<void>;
  /** Asks the provider. When that fails, these are the models of the last time, with the `problem`. */
  aiModels(id: string): Promise<AiModels>;
  /** Sends one fixed sentence, and never an article. Rejects when the model cannot answer. */
  testAi(id: string, model: string): Promise<boolean>;
  /** "Try again", whatever the connection waits for. */
  retryAi(id: string): Promise<void>;
  /** Tests the model first, and keeps the choice of before when it fails. `null` is "Auto", which does nothing yet. */
  chooseAiModel(job: AiJobKind, connection: string, model: string | null): Promise<boolean>;
  setAiAutomatic(job: AiJobKind, automatic: boolean): Promise<boolean>;
  /** Only a limit that is raised asks. */
  setAiLimit(limit: AiLimit): Promise<boolean>;
  /** For a feed of `AiStatus.feeds`. Only allowing asks. */
  setFeedAi(id: string, allowed: boolean): Promise<boolean>;
  /**
   * What both sides have, for the choice that `needsChoice` asks for. It asks the server, which can take half a
   * minute, and changes nothing. Rejects with `waits` when the user has to do something else first.
   */
  compareServer(): Promise<FirstSync>;
  /**
   * With "both", our feeds go to the server with the next sync; with "take", they stay only here. Those of the
   * server come at once with either. Pass on `connection` and `new` of `compareServer`: if there are more by now,
   * and more than 100, all of them wait. After an error nothing was chosen. `not_connected` also means that the
   * choice was made already.
   */
  chooseFirstSync(connection: string, choice: FirstChoice, seen: number): Promise<TakenFeeds>;
  /** What to tell and ask about the feeds of the server, from the last sync. `null` without a server. */
  serverFeeds(): Promise<ServerFeeds | null>;
  /**
   * For feeds of `gone`: removes them here too, which `restoreFeed` undoes, or keeps them only here. Resolves to how
   * many. One that is back on the server, or was answered already, is left as it is.
   */
  answerGoneFeeds(connection: string, ids: string[], remove: boolean): Promise<number>;
  /** For feeds of `waiting`: they come with the next sync, or stay only there. Resolves to how many. */
  answerNewFeeds(connection: string, ids: string[], letIn: boolean): Promise<number>;
  /** Each of these returns a function that stops listening. */
  onArticlesChanged(callback: () => void): () => void;
  /**
   * Icons or thumbnails arrived, or the user turned thumbnails off or on. However many arrive, it comes at
   * most every 10 seconds, and for a hidden window once, when it is shown.
   *
   * Load no list for it: that would move articles, and Home would pick new ones for Priority. Ask
   * `pictures` for the cards that are there. Cards that were asked for before this and come after it may
   * lack the new ones, so ask for these too. `feeds()` and `openArticle(id, false)` have the new icons,
   * and loading them moves nothing.
   */
  onPicturesChanged(callback: () => void): () => void;
  /**
   * Thumbnails arrived for cards that `picturesInView` named. It comes at most every half a second. Ask
   * `pictures` for the cards on the screen: the others get theirs when they are in view again.
   */
  onInViewChanged(callback: () => void): () => void;
  /** An update became ready, or is no longer offered. */
  onUpdateChanged(callback: () => void): () => void;
  /** The user chose "Check for updates" in the menu of the system. */
  onCheckUpdatesChosen(callback: () => void): () => void;
  /** The user chose "Pause" in the menu of the icon. */
  onPauseChosen(callback: () => void): () => void;
}

/** The real one inside the app, sample data in a browser. */
export function getApi(): Api {
  return isTauri() ? tauriApi : sampleApi;
}
