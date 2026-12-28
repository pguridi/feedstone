import { type InvokeArgs, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Api } from ".";
import { toErrorCode, toUpdateError } from "./errors";

/** Rust answers with a code. Tauri itself answers with a sentence, for example to a refused call. */
const call = <T>(command: string, args?: InvokeArgs): Promise<T> =>
  invoke<T>(command, args).catch((error: unknown) => {
    throw toErrorCode(error);
  });

const callUpdates = <T>(command: string): Promise<T> =>
  invoke<T>(command).catch((error: unknown) => {
    throw toUpdateError(error);
  });

function hear(event: string, callback: () => void) {
  const listening = listen(event, callback);
  return () => void listening.then((stop) => stop());
}

/** Calls the commands in `crates/desktop`. */
export const tauriApi: Api = {
  home: (cursor) => call("home", { cursor }),
  saved: (cursor) => call("saved", { cursor }),
  morePriority: () => call("more_priority"),
  openArticle: (id, asked) => call("open_article", { id, asked }),
  setDone: (id, done) => call("set_done", { id, done }),
  setSaved: (id, saved) => call("set_saved", { id, saved }),
  openOriginal: (id) => call("open_original", { id }),
  openLink: (articleId, link, url) => call("open_link", { articleId, link, url }),
  feeds: () => call("feeds"),
  addFeed: (link) => call("add_feed", { link }),
  removeFeed: (id) => call("remove_feed", { id }),
  restoreFeed: (id) => call("restore_feed", { id }),
  setFeedImportant: (id, important) => call("set_feed_important", { id, important }),
  refresh: () => call("refresh"),
  settings: () => call("settings"),
  saveSettings: (settings) => call("save_settings", { settings }),
  updateInfo: () => call("update_info"),
  checkForUpdates: () => callUpdates("check_for_updates"),
  restartToUpdate: () => callUpdates("restart_to_update"),
  onArticlesChanged: (callback) => hear("articles-changed", callback),
  onUpdateChanged: (callback) => hear("update-changed", callback),
  onCheckUpdatesChosen: (callback) => hear("check-updates-chosen", callback),
};
