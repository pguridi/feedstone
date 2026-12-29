import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { afterEach, expect, test, vi } from "vitest";
import capability from "../../../crates/desktop/capabilities/main.json";
import { type Api, getApi } from ".";
import { sampleApi } from "./sample";
import type { Settings } from "./types";

function insideTauri(answer: (command: string, args: unknown) => unknown) {
  vi.stubGlobal("isTauri", true);
  mockIPC(answer, { shouldMockEvents: true });
}

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

test("a browser gets the sample data", () => {
  expect(getApi()).toBe(sampleApi);
});

test("inside Tauri each method calls its own command, and no permission is left over", async () => {
  const calls: [string, unknown][] = [];
  insideTauri((command, args) => void calls.push([command, args]));
  const settings = { language: "auto" } as Settings;
  const api = getApi();
  const methods: { [K in Exclude<keyof Api, `on${string}`>]: () => Promise<unknown> } = {
    home: () => api.home(null),
    saved: () => api.saved("c"),
    morePriority: () => api.morePriority(),
    openArticle: () => api.openArticle("1", true),
    articleVersions: () => api.articleVersions("1"),
    openVersion: () => api.openVersion("1", "v"),
    compareVersions: () => api.compareVersions("1", "v", null),
    showNewest: () => api.showNewest("1"),
    setDone: () => api.setDone("1", true),
    setSaved: () => api.setSaved("1", false),
    openOriginal: () => api.openOriginal("1"),
    openLink: () => api.openLink("1", 2, "https://a.example/"),
    feeds: () => api.feeds(),
    addFeed: () => api.addFeed("https://example.com"),
    removeFeed: () => api.removeFeed("f"),
    restoreFeed: () => api.restoreFeed("f"),
    setFeedImportant: () => api.setFeedImportant("f", true),
    setFeedPrivate: () => api.setFeedPrivate("f", true),
    setFeedFullPage: () => api.setFeedFullPage("f", false),
    setFeedInterval: () => api.setFeedInterval("f", "h3"),
    setFeedTopic: () => api.setFeedTopic("f", { type: "topic", id: "t" }),
    topics: () => api.topics(),
    setTopics: () => api.setTopics(["t"]),
    renameFeed: () => api.renameFeed("f", null),
    allowPrivateFeed: () => api.allowPrivateFeed("http://nas.example/"),
    unread: () => api.unread(),
    search: () => api.search("a", "c"),
    findPodcasts: () => api.findPodcasts("a"),
    catalogue: () => api.catalogue(),
    followCatalogue: () => api.followCatalogue(["c"]),
    lookAtCatalogue: () => api.lookAtCatalogue("c"),
    retryFeed: () => api.retryFeed("f", true),
    findReplacement: () => api.findReplacement("f"),
    replaceFeed: () => api.replaceFeed("f", "https://new.example/feed"),
    undoReplace: () => api.undoReplace("f"),
    importFeeds: () => api.importFeeds(),
    exportFeeds: () => api.exportFeeds(true),
    openDiscussion: () => api.openDiscussion("1", 0, "https://a.example/"),
    folders: () => api.folders(),
    createFolder: () => api.createFolder(null, "n"),
    renameFolder: () => api.renameFolder("d", "n"),
    moveNode: () => api.moveNode("p", "d", null),
    removePlace: () => api.removePlace("p"),
    removeFolder: () => api.removeFolder("d"),
    restoreFolder: () => api.restoreFolder("d"),
    articlesIn: () => api.articlesIn({ type: "folder", id: "d" }, null),
    doneAll: () => api.doneAll({ type: "feed", id: "f" }, "7"),
    undoDoneAll: () => api.undoDoneAll("2026-12-27T00:00:00Z"),
    refresh: () => api.refresh(),
    settings: () => api.settings(),
    saveSettings: () => api.saveSettings(settings),
    updateInfo: () => api.updateInfo(),
    checkForUpdates: () => api.checkForUpdates(),
    restartToUpdate: () => api.restartToUpdate(),
    savePosition: () => api.savePosition("1", 754.9),
    notePosition: () => api.notePosition("1", 754.9),
    mediaProblem: () => api.mediaProblem("1", "episode", "0a1b2c3d"),
    setPlaying: () => api.setPlaying(true),
    launchAtLogin: () => api.launchAtLogin(),
    setLaunchAtLogin: () => api.setLaunchAtLogin(true),
    closeMedia: () => api.closeMedia(3),
    nextMediaLoad: () => api.nextMediaLoad(),
    pictures: () => api.pictures(["1", "2"]),
    picturesInView: () => api.picturesInView(["1", "2"]),
    syncStatus: () => api.syncStatus(),
    connectServer: () => api.connectServer("https://rss.example/", "ana", "made up"),
    disconnectServer: () => api.disconnectServer(),
    aiStatus: () => api.aiStatus(),
    connectAi: () => api.connectAi("own", "made up", "http://nas.local/v1"),
    disconnectAi: () => api.disconnectAi("c"),
    aiModels: () => api.aiModels("c"),
    testAi: () => api.testAi("c", "m"),
    retryAi: () => api.retryAi("c"),
    chooseAiModel: () => api.chooseAiModel("labels", "c", null),
    setAiAutomatic: () => api.setAiAutomatic("labels", true),
    setAiLimit: () => api.setAiLimit({ type: "dollars", most: 1 }),
    setFeedAi: () => api.setFeedAi("f", true),
    compareServer: () => api.compareServer(),
    chooseFirstSync: () => api.chooseFirstSync("s", "both", 3),
    serverFeeds: () => api.serverFeeds(),
    answerGoneFeeds: () => api.answerGoneFeeds("s", ["f"], true),
    answerNewFeeds: () => api.answerNewFeeds("s", ["w"], false),
  };
  for (const call of Object.values(methods)) await call();

  expect(calls).toEqual([
    ["home", { cursor: null, isBehind: false }],
    ["saved", { cursor: "c" }],
    ["more_priority", {}],
    ["open_article", { id: "1", asked: true }],
    ["article_versions", { id: "1" }],
    ["open_version", { id: "1", version: "v" }],
    ["compare_versions", { id: "1", from: "v", to: null }],
    ["show_newest", { id: "1" }],
    ["set_done", { id: "1", done: true }],
    ["set_saved", { id: "1", saved: false }],
    ["open_original", { id: "1" }],
    ["open_link", { articleId: "1", link: 2, url: "https://a.example/", version: null }],
    ["feeds", {}],
    ["add_feed", { link: "https://example.com" }],
    ["remove_feed", { id: "f" }],
    ["restore_feed", { id: "f" }],
    ["set_feed_important", { id: "f", important: true }],
    ["set_feed_private", { id: "f", isPrivate: true }],
    ["set_feed_full_page", { id: "f", fullPage: false }],
    ["set_feed_interval", { id: "f", interval: "h3" }],
    ["set_feed_topic", { id: "f", topic: { type: "topic", id: "t" } }],
    ["topics", {}],
    ["set_topics", { ids: ["t"] }],
    ["rename_feed", { id: "f", name: null }],
    ["allow_private_feed", { link: "http://nas.example/" }],
    ["unread", {}],
    ["search", { query: "a", cursor: "c" }],
    ["find_podcasts", { text: "a" }],
    ["catalogue", {}],
    ["follow_catalogue", { ids: ["c"] }],
    ["look_at_catalogue", { id: "c" }],
    ["retry_feed", { id: "f", accept: true }],
    ["find_replacement", { id: "f" }],
    ["replace_feed", { id: "f", link: "https://new.example/feed" }],
    ["undo_replace", { id: "f" }],
    ["import_feeds", {}],
    ["export_feeds", { includePrivate: true }],
    ["open_discussion", { articleId: "1", source: 0, url: "https://a.example/" }],
    ["folders", {}],
    ["create_folder", { parent: null, name: "n" }],
    ["rename_folder", { id: "d", name: "n" }],
    ["move_node", { id: "p", folder: "d", before: null }],
    ["remove_place", { id: "p" }],
    ["remove_folder", { id: "d" }],
    ["restore_folder", { id: "d" }],
    ["articles_in", { list: { type: "folder", id: "d" }, cursor: null }],
    ["done_all", { list: { type: "feed", id: "f" }, moment: "7" }],
    ["undo_done_all", { at: "2026-12-27T00:00:00Z" }],
    ["refresh", {}],
    ["settings", {}],
    ["save_settings", { settings }],
    ["update_info", {}],
    ["check_for_updates", {}],
    ["restart_to_update", {}],
    ["save_position", { articleId: "1", seconds: 754.9 }],
    ["note_position", { articleId: "1", seconds: 754.9 }],
    ["media_problem", { articleId: "1", item: "episode", hash: "0a1b2c3d" }],
    ["set_playing", { playing: true }],
    ["launch_at_login", {}],
    ["set_launch_at_login", { on: true }],
    ["close_media", { load: 3 }],
    ["next_media_load", {}],
    ["pictures", { articleIds: ["1", "2"] }],
    ["pictures_in_view", { articleIds: ["1", "2"] }],
    ["sync_status", {}],
    ["connect_server", { address: "https://rss.example/", name: "ana", password: "made up" }],
    ["disconnect_server", {}],
    ["ai_status", {}],
    ["connect_ai", { provider: "own", key: "made up", address: "http://nas.local/v1", replaces: null }],
    ["disconnect_ai", { id: "c" }],
    ["ai_models", { id: "c" }],
    ["test_ai", { id: "c", model: "m" }],
    ["retry_ai", { id: "c" }],
    ["choose_ai_model", { job: "labels", connection: "c", model: null }],
    ["set_ai_automatic", { job: "labels", automatic: true }],
    ["set_ai_limit", { limit: { type: "dollars", most: 1 } }],
    ["set_feed_ai", { id: "f", allowed: true }],
    ["compare_server", {}],
    ["choose_first_sync", { connection: "s", choice: "both", seen: 3 }],
    ["server_feeds", {}],
    ["answer_gone_feeds", { connection: "s", ids: ["f"], remove: true }],
    ["answer_new_feeds", { connection: "s", ids: ["w"], letIn: false }],
  ]);
  const used = calls.map(([command]) => `allow-${command.replaceAll("_", "-")}`);
  const events = ["core:event:allow-listen", "core:event:allow-unlisten"];
  expect([...used, ...events].sort()).toEqual([...capability.permissions].sort());
});

test("a link of an old version is opened by its version", async () => {
  const calls: unknown[] = [];
  insideTauri((command, args) => void calls.push([command, args]));
  await getApi().openLink("1", 2, "https://a.example/", "v");
  expect(calls).toEqual([["open_link", { articleId: "1", link: 2, url: "https://a.example/", version: "v" }]]);
});

test("a refused call rejects with the code from Rust", async () => {
  insideTauri(() => Promise.reject("not_found"));
  await expect(getApi().openArticle("1", true)).rejects.toBe("not_found");
});

test.each([
  ["a sentence from Tauri", "add_feed not allowed on window main"],
  ["an error", new Error("not_found")],
  ["nothing", undefined],
  ["the name of a built-in property", "constructor"],
])("%s becomes an unknown error", async (_name, reason) => {
  insideTauri(() => Promise.reject(reason));
  await expect(getApi().feeds()).rejects.toBe("unknown");
});

test("an update that fails rejects with its own code", async () => {
  insideTauri(() => Promise.reject("not_installed"));
  await expect(getApi().restartToUpdate()).rejects.toBe("not_installed");
  insideTauri(() => Promise.reject("a sentence from Tauri"));
  await expect(getApi().checkForUpdates()).rejects.toBe("unavailable");
});

test("a command of the AI rejects with a code that has a text", async () => {
  for (const [reason, code] of [
    ["model_gone", "model_gone"],
    ["not_allowed", "not_allowed"],
    // No command of the AI gives it, so it has no text there.
    ["not_opml", "unknown"],
    ["invalid args `key` for command `connect_ai`", "unknown"],
    ["constructor", "unknown"],
  ]) {
    insideTauri(() => Promise.reject(reason));
    await expect(getApi().connectAi("openai", "made up")).rejects.toBe(code);
  }
});

test("a command of the sync rejects with a code of its own or a usual one", async () => {
  for (const [reason, code] of [
    ["wrong_login", "wrong_login"],
    ["not_allowed", "not_allowed"],
    ["invalid args `password` for command `connect_server`", "unknown"],
    ["constructor", "unknown"],
  ]) {
    insideTauri(() => Promise.reject(reason));
    await expect(getApi().connectServer("https://rss.example/", "ana", "made up")).rejects.toBe(code);
  }
});

test.each([
  ["onArticlesChanged", "articles-changed"],
  ["onPicturesChanged", "pictures-changed"],
  ["onInViewChanged", "in-view-changed"],
  ["onUpdateChanged", "update-changed"],
  ["onCheckUpdatesChosen", "check-updates-chosen"],
  ["onPauseChosen", "pause-chosen"],
] as const)("%s hears %s until the listener is removed", async (method, event) => {
  insideTauri(() => null);
  const callback = vi.fn();
  const stop = getApi()[method](callback);
  await emit(event);
  expect(callback).toHaveBeenCalledOnce();
  stop();
  await vi.waitFor(async () => {
    callback.mockClear();
    await emit(event);
    expect(callback).not.toHaveBeenCalled();
  });
});
