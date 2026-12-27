import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Api } from ".";

/** Calls the commands in `crates/desktop`. */
export const tauriApi: Api = {
  home: (cursor) => invoke("home", { cursor }),
  saved: (cursor) => invoke("saved", { cursor }),
  morePriority: () => invoke("more_priority"),
  openArticle: (id) => invoke("open_article", { id }),
  setDone: (id, done) => invoke("set_done", { id, done }),
  setSaved: (id, saved) => invoke("set_saved", { id, saved }),
  openOriginal: (id) => invoke("open_original", { id }),
  openLink: (articleId, link) => invoke("open_link", { articleId, link }),
  feeds: () => invoke("feeds"),
  addFeed: (link) => invoke("add_feed", { link }),
  removeFeed: (id) => invoke("remove_feed", { id }),
  setFeedImportant: (id, important) => invoke("set_feed_important", { id, important }),
  refresh: () => invoke("refresh"),
  settings: () => invoke("settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  onArticlesChanged: (callback) => {
    const listening = listen("articles-changed", callback);
    return () => void listening.then((stop) => stop());
  },
};
