/// Every command in `src/lib.rs`. One that is missing here is refused at run time.
const COMMANDS: &[&str] = &[
    "home",
    "saved",
    "more_priority",
    "open_article",
    "set_done",
    "set_saved",
    "open_original",
    "open_link",
    "feeds",
    "add_feed",
    "remove_feed",
    "restore_feed",
    "set_feed_important",
    "refresh",
    "settings",
    "save_settings",
    "update_info",
    "check_for_updates",
    "restart_to_update",
    "search",
    "find_podcasts",
    "starter_topics",
    "add_starter",
    "import_feeds",
    "export_feeds",
    "open_discussion",
    "allow_private_feed",
    "set_feed_private",
    "set_feed_full_page",
    "set_feed_interval",
    "folders",
    "create_folder",
    "rename_folder",
    "move_node",
    "remove_place",
    "remove_folder",
    "restore_folder",
    "articles_in",
    "done_all",
    "undo_done_all",
    "rename_feed",
    "unread",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("the Tauri configuration is valid");
}
