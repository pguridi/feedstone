import { type InvokeArgs, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Api } from ".";
import { toAiError, toErrorCode, toSyncError, toUpdateError } from "./errors";

/** Rust answers with a code. Tauri itself answers with a sentence, for example to a refused call. */
const caller = (toCode: (error: unknown) => string) =>
  <T>(command: string, args?: InvokeArgs): Promise<T> =>
    invoke<T>(command, args).catch((error: unknown) => {
      throw toCode(error);
    });

const call = caller(toErrorCode);
const callUpdates = caller(toUpdateError);
const callSync = caller(toSyncError);
const callAi = caller(toAiError);

function hear(event: string, callback: () => void) {
  const listening = listen(event, callback);
  return () => void listening.then((stop) => stop());
}

/** Calls the commands in `crates/desktop`. */
export const tauriApi: Api = {
  home: (cursor, isBehind = false) => call("home", { cursor, isBehind }),
  saved: (cursor) => call("saved", { cursor }),
  morePriority: () => call("more_priority"),
  openArticle: (id, asked) => call("open_article", { id, asked }),
  articleVersions: (id) => call("article_versions", { id }),
  openVersion: (id, version) => call("open_version", { id, version }),
  compareVersions: (id, from, to) => call("compare_versions", { id, from, to }),
  showNewest: (id) => call("show_newest", { id }),
  setDone: (id, done) => call("set_done", { id, done }),
  setSaved: (id, saved) => call("set_saved", { id, saved }),
  openOriginal: (id) => call("open_original", { id }),
  openLink: (articleId, link, url, version = null) => call("open_link", { articleId, link, url, version }),
  feeds: () => call("feeds"),
  addFeed: (link) => call("add_feed", { link }),
  removeFeed: (id) => call("remove_feed", { id }),
  restoreFeed: (id) => call("restore_feed", { id }),
  setFeedImportant: (id, important) => call("set_feed_important", { id, important }),
  setFeedPrivate: (id, isPrivate) => call("set_feed_private", { id, isPrivate }),
  setFeedFullPage: (id, fullPage) => call("set_feed_full_page", { id, fullPage }),
  setFeedInterval: (id, interval) => call("set_feed_interval", { id, interval }),
  setFeedTopic: (id, topic) => call("set_feed_topic", { id, topic }),
  topics: () => call("topics"),
  setTopics: (ids) => call("set_topics", { ids }),
  renameFeed: (id, name) => call("rename_feed", { id, name }),
  allowPrivateFeed: (link) => call("allow_private_feed", { link }),
  unread: () => call("unread"),
  search: (query, cursor) => call("search", { query, cursor }),
  findPodcasts: (text) => call("find_podcasts", { text }),
  catalogue: () => call("catalogue"),
  followCatalogue: (ids) => call("follow_catalogue", { ids }),
  lookAtCatalogue: (id) => call("look_at_catalogue", { id }),
  retryFeed: (id, accept) => call("retry_feed", { id, accept }),
  findReplacement: (id) => call("find_replacement", { id }),
  replaceFeed: (id, link) => call("replace_feed", { id, link }),
  undoReplace: (id) => call("undo_replace", { id }),
  importFeeds: () => call("import_feeds"),
  exportFeeds: (includePrivate) => call("export_feeds", { includePrivate }),
  openDiscussion: (articleId, source, url) => call("open_discussion", { articleId, source, url }),
  folders: () => call("folders"),
  createFolder: (parent, name) => call("create_folder", { parent, name }),
  renameFolder: (id, name) => call("rename_folder", { id, name }),
  moveNode: (id, folder, before) => call("move_node", { id, folder, before }),
  removePlace: (id) => call("remove_place", { id }),
  removeFolder: (id) => call("remove_folder", { id }),
  restoreFolder: (id) => call("restore_folder", { id }),
  articlesIn: (list, cursor) => call("articles_in", { list, cursor }),
  doneAll: (list, moment) => call("done_all", { list, moment }),
  undoDoneAll: (at) => call("undo_done_all", { at }),
  refresh: () => call("refresh"),
  settings: () => call("settings"),
  saveSettings: (settings) => call("save_settings", { settings }),
  updateInfo: () => call("update_info"),
  checkForUpdates: () => callUpdates("check_for_updates"),
  restartToUpdate: () => callUpdates("restart_to_update"),
  savePosition: (articleId, seconds) => call("save_position", { articleId, seconds }),
  notePosition: (articleId, seconds) => call("note_position", { articleId, seconds }),
  mediaProblem: (articleId, item, hash) => call("media_problem", { articleId, item, hash }),
  setPlaying: (playing) => call("set_playing", { playing }),
  launchAtLogin: () => call("launch_at_login"),
  setLaunchAtLogin: (on) => call("set_launch_at_login", { on }),
  closeMedia: (load) => call("close_media", { load }),
  nextMediaLoad: () => call("next_media_load"),
  pictures: (articleIds) => call("pictures", { articleIds }),
  picturesInView: (articleIds) => call("pictures_in_view", { articleIds }),
  syncStatus: () => callSync("sync_status"),
  connectServer: (address, name, password) => callSync("connect_server", { address, name, password }),
  disconnectServer: () => callSync("disconnect_server"),
  aiStatus: () => callAi("ai_status"),
  connectAi: (provider, key, address = null, replaces = null) =>
    callAi("connect_ai", { provider, key, address, replaces }),
  disconnectAi: (id) => callAi("disconnect_ai", { id }),
  aiModels: (id) => callAi("ai_models", { id }),
  testAi: (id, model) => callAi("test_ai", { id, model }),
  retryAi: (id) => callAi("retry_ai", { id }),
  chooseAiModel: (job, connection, model) => callAi("choose_ai_model", { job, connection, model }),
  setAiAutomatic: (job, automatic) => callAi("set_ai_automatic", { job, automatic }),
  setAiLimit: (limit) => callAi("set_ai_limit", { limit }),
  setFeedAi: (id, allowed) => callAi("set_feed_ai", { id, allowed }),
  compareServer: () => callSync("compare_server"),
  chooseFirstSync: (connection, choice, seen) => callSync("choose_first_sync", { connection, choice, seen }),
  serverFeeds: () => callSync("server_feeds"),
  answerGoneFeeds: (connection, ids, remove) => callSync("answer_gone_feeds", { connection, ids, remove }),
  answerNewFeeds: (connection, ids, letIn) => callSync("answer_new_feeds", { connection, ids, letIn }),
  onArticlesChanged: (callback) => hear("articles-changed", callback),
  onPicturesChanged: (callback) => hear("pictures-changed", callback),
  onInViewChanged: (callback) => hear("in-view-changed", callback),
  onUpdateChanged: (callback) => hear("update-changed", callback),
  onCheckUpdatesChosen: (callback) => hear("check-updates-chosen", callback),
  onPauseChosen: (callback) => hear("pause-chosen", callback),
};
