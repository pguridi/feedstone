//! The feedstone app: a window, and the short list of commands it may call.

mod ai;
#[cfg(target_os = "macos")]
mod alert;
mod api;
mod backend;
mod catalogue;
mod catch_up;
mod changes;
mod channel;
mod commands;
mod dialogs;
mod images;
mod listening;
mod lock;
mod login;
mod media;
mod menu;
mod moving;
mod package;
mod podcasts;
mod refresh;
mod replace;
mod secrets;
mod sync;
#[cfg(test)]
#[path = "../tests/common/folder.rs"]
mod test_folder;
mod texts;
mod tray;
#[cfg(feature = "update-trial")]
mod trial;
mod updates;
mod versions;
mod view;
mod window;

pub use backend::{Browser, Options, open_in_browser};
#[cfg(target_os = "macos")]
pub use dialogs::alert_of;
pub use dialogs::{Dialogs, Question, Reader};
pub use lock::take as take_lock;
#[cfg(target_os = "macos")]
pub use login::LaunchAgent;
pub use login::Login;
pub use menu::with_menu;
pub use secrets::SecretStore;
pub use tray::{chosen as icon_chosen, icon_is_there, menu as icon_menu};
pub use updates::{Restart, UpdateOptions};
pub use window::{hide, is_shown, show};

use std::{collections::HashSet, env, panic, sync::Arc, thread, time::Duration};

use backend::{Connection, backend, data_folder};
use channel::Channel;
use feedstone_core::{
    fetch::Fetcher,
    settings::{Language, Settings},
};
use login::AtLogin;
#[cfg(target_os = "macos")]
use tauri::ActivationPolicy;
use tauri::{App, AppHandle, Builder, Config, Context, Manager, RunEvent, Runtime};

/// Builds the app without starting it, so tests can use a runtime without a screen.
pub fn build<R: Runtime>(builder: Builder<R>, options: Options) -> tauri::Result<App<R>> {
    build_as(builder, options, context())
}

/// The configuration and files that this app was built with.
pub fn context<R: Runtime>() -> Context<R> {
    tauri::generate_context!()
}

/// Like [`build`], for a test that needs the app of another channel or version.
pub fn build_as<R: Runtime>(
    mut builder: Builder<R>,
    options: Options,
    context: Context<R>,
) -> tauri::Result<App<R>> {
    if Channel::of(context.config()).has_updates() {
        // For Rust only: no capability names its commands, so the UI cannot call them.
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let Options {
        folder,
        fetcher,
        browser,
        dialogs,
        secrets,
        updates,
        login,
        is_hidden,
        refresh_wait,
    } = options;
    if dialogs.is_none() {
        // For Rust only too. It would bring the plugin for files, which stays out.
        builder = builder.plugin(tauri_plugin_dialog::init());
    }
    #[cfg(target_os = "macos")]
    if is_hidden {
        // It must not take the keyboard from whoever has just logged in.
        builder = builder.activate_ignoring_other_apps(false);
    }
    // A new command also goes in `build.rs` and `capabilities/main.json`.
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = media::serve(images::serve(builder))
        .manage(Connection::new(
            folder,
            fetcher,
            browser,
            dialogs,
            secrets,
            refresh_wait,
        ))
        .manage(updates::Updates::new(updates))
        .manage(AtLogin::new(login))
        .manage(changes::Missed::default())
        .manage(window::Life::default())
        .manage(listening::Noted::default())
        .manage(tray::Tray::<R>::default())
        .setup(move |app| {
            if !is_hidden {
                window::open(app.handle())?;
            }
            // Opening the store can take long after an update, and the window is there meanwhile.
            let app = app.handle().clone();
            thread::spawn(move || {
                start(&app);
                catch_up(&app);
            });
            Ok(())
        })
        // Each hears of both menus.
        .on_menu_event(menu::chosen)
        .on_menu_event(tray::chosen)
        .invoke_handler(tauri::generate_handler![
            commands::home,
            commands::saved,
            commands::more_priority,
            commands::open_article,
            commands::article_versions,
            commands::open_version,
            commands::compare_versions,
            commands::show_newest,
            commands::set_done,
            commands::set_saved,
            commands::open_original,
            commands::open_link,
            commands::feeds,
            commands::add_feed,
            commands::remove_feed,
            commands::restore_feed,
            commands::set_feed_important,
            commands::refresh,
            commands::settings,
            commands::save_settings,
            commands::update_info,
            commands::check_for_updates,
            commands::restart_to_update,
            commands::search,
            commands::find_podcasts,
            commands::import_feeds,
            commands::export_feeds,
            commands::open_discussion,
            commands::allow_private_feed,
            commands::set_feed_private,
            commands::set_feed_full_page,
            commands::set_feed_interval,
            commands::folders,
            commands::create_folder,
            commands::rename_folder,
            commands::move_node,
            commands::remove_place,
            commands::remove_folder,
            commands::restore_folder,
            commands::articles_in,
            commands::done_all,
            commands::undo_done_all,
            commands::rename_feed,
            commands::unread,
            commands::save_position,
            commands::note_position,
            commands::media_problem,
            commands::set_playing,
            commands::launch_at_login,
            commands::set_launch_at_login,
            commands::close_media,
            commands::next_media_load,
            commands::catalogue,
            commands::follow_catalogue,
            commands::look_at_catalogue,
            commands::retry_feed,
            commands::find_replacement,
            commands::replace_feed,
            commands::undo_replace,
            commands::pictures,
            commands::topics,
            commands::set_topics,
            commands::set_feed_topic,
            commands::pictures_in_view,
            commands::sync_status,
            commands::connect_server,
            commands::disconnect_server,
            commands::compare_server,
            commands::choose_first_sync,
            commands::server_feeds,
            commands::answer_gone_feeds,
            commands::answer_new_feeds,
            commands::ai_status,
            commands::connect_ai,
            commands::disconnect_ai,
            commands::ai_models,
            commands::test_ai,
            commands::retry_ai,
            commands::choose_ai_model,
            commands::set_ai_automatic,
            commands::set_ai_limit,
            commands::set_feed_ai,
        ])
        .build(context)?;
    #[cfg(target_os = "macos")]
    if is_hidden {
        // Before it runs, so that its icon does not appear in the Dock first.
        app.set_activation_policy(ActivationPolicy::Accessory);
    }
    Ok(app)
}

/// What the app does when it starts, with or without its window. It waits for the store. A database
/// that cannot be opened does not stop it: every command then answers `storage`, and the window says
/// so.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    app.state::<AtLogin>().follow();
    let settings = backend(app).and_then(|backend| Ok(backend.store.settings()?));
    if let Ok(settings) = settings {
        apply(app, &settings);
        window::end_if_closed(app);
    }
    refresh::start(app);
    updates::start(app);
}

/// Does what the settings say about the app itself.
fn apply<R: Runtime>(app: &AppHandle<R>, settings: &Settings) {
    window::set_keep_running(app, settings.keep_running);
    // Menus can only change on the main thread. The settings are saved, whatever happens to it.
    let language = settings.language;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = menu::translate(&handle, language);
        let _ = tray::translate(&handle, language);
    });
}

/// Does what an earlier version of the app or a crash left. After the window is open, so that it does
/// not wait.
pub fn catch_up<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(backend) = backend(app) {
        backend.catch_up();
        backend.clean_up_secrets();
    }
}

/// For how long a second copy of the app waits for the first one to end. After an update both run for
/// a moment.
const PATIENCE: Duration = Duration::from_secs(10);

/// What happens to the app while it runs.
pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: RunEvent) {
    match event {
        RunEvent::WindowEvent { label, event, .. } if label == window::MAIN => {
            window::on_event(app, &event);
        }
        RunEvent::Ready => window::show_without_icon(app),
        // A click in the Dock, or the app was opened again.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::reopened(app),
        // However it ends, also when only the system says so. An update restarts the app without it.
        RunEvent::Exit => listening::write(app),
        _ => {}
    }
}

/// Runs the app, unless another copy uses the same data. Then it ends, and says so only on stderr.
pub fn run_one_copy<R: Runtime>(
    app: App<R>,
    patience: Duration,
    on_event: impl Fn(&AppHandle<R>, RunEvent) + 'static,
) {
    let folder = data_folder(app.handle()).ok();
    // Where there are no locks the app works too, as it did without them.
    let lock = folder.and_then(|folder| lock::take(&folder, patience).ok());
    if matches!(lock, Some(None)) {
        eprintln!("feedstone: it already runs with the same data, perhaps without a window");
        return;
    }
    app.run(on_event);
    drop(lock);
}

pub fn run() {
    #[cfg(feature = "update-trial")]
    trial::only_in_the_script();
    hide_panic_messages();
    let context = context();
    let options = real_options(context.config());
    let app = build_as(with_menu(Builder::default()), options, context).expect("the app starts");
    #[cfg(feature = "update-trial")]
    trial::start(app.handle());
    run_one_copy(app, PATIENCE, |app, event| {
        // Only here, because no test may put an icon in the menu bar of whoever runs it. Without one
        // the app has its icon in the Dock, also when it started hidden.
        if matches!(event, RunEvent::Ready) && tray::start(app, Language::Auto).is_err() {
            #[cfg(target_os = "macos")]
            let _ = app.set_activation_policy(ActivationPolicy::Regular);
        }
        on_event(app, event);
    });
}

/// Prints only where a task panicked. The usual message could repeat part of an article or a link.
fn hide_panic_messages() {
    panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string);
        eprintln!("feedstone: a task failed at {}", place.unwrap_or_default());
    }));
}

fn real_options(config: &Config) -> Options {
    Options {
        folder: None,
        // No private address is allowed.
        fetcher: Fetcher::new(HashSet::new()),
        browser: Arc::new(open_in_browser),
        dialogs: None,
        secrets: SecretStore::of(config),
        updates: UpdateOptions::new(Fetcher::new(update_hosts(config))),
        login: login::of_this_app(config),
        is_hidden: login::is_hidden(env::args_os()),
        refresh_wait: refresh::REFRESH_WAIT,
    }
}

/// The private hosts that updates may come from: none in a real app.
#[cfg(not(feature = "update-trial"))]
fn update_hosts(_: &Config) -> HashSet<(String, u16)> {
    HashSet::new()
}

#[cfg(feature = "update-trial")]
use trial::update_hosts;

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, process::Command, time::Duration};

    use feedstone_core::fetch::{FetchError, Request};
    use serde_json::json;
    use tauri::test::MockRuntime;

    use super::*;

    #[tokio::test]
    async fn the_real_app_reaches_no_private_address() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let request = Request {
            url: url.parse().unwrap(),
            etag: None,
            last_modified: None,
            read: None,
            max_bytes: 1000,
        };
        let mut context = context::<MockRuntime>();
        let updater = json!({ "pubkey": "", "endpoints": [url] });
        let plugins = &mut context.config_mut().plugins.0;
        plugins.insert("updater".into(), updater);
        let options = real_options(context.config());
        let answer = options.fetcher.get(request.clone()).await;
        assert_eq!(answer.map(|_| ()), Err(FetchError::BlockedAddress));
        let answer = options.updates.fetcher.get(request).await;
        assert_eq!(answer.map(|_| ()), Err(FetchError::BadScheme));
    }

    #[test]
    fn the_real_app_refreshes_on_a_click_at_most_every_10_seconds() {
        let options = real_options(context::<MockRuntime>().config());
        assert_eq!(options.refresh_wait, Duration::from_secs(10));
    }

    /// A second lock, besides the options of the tests: they run from no installed app.
    #[test]
    fn a_program_of_the_tests_cannot_open_at_login() {
        let mut context = context::<MockRuntime>();
        for identifier in ["dev.feedstone.app", "dev.feedstone.app.dev"] {
            context.config_mut().identifier = identifier.into();
            let options = real_options(context.config());
            assert!(options.login.is_none());
            assert!(!options.is_hidden);
        }
    }

    #[test]
    fn a_panic_prints_its_place_but_not_its_message() {
        const INSIDE: &str = "FEEDSTONE_TEST_PANIC";
        if env::var_os(INSIDE).is_some() {
            hide_panic_messages();
            panic!("https://a.example/?token=secret");
        }
        // The hook belongs to a whole process, so this test runs again in its own.
        let name = "tests::a_panic_prints_its_place_but_not_its_message";
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(INSIDE, "1")
            .output()
            .unwrap();
        let printed =
            String::from_utf8_lossy(&output.stderr) + String::from_utf8_lossy(&output.stdout);
        assert!(printed.contains("feedstone: a task failed at"), "{printed}");
        assert!(!printed.contains("secret"), "{printed}");
    }
}
