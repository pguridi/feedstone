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
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("the Tauri configuration is valid");
}
