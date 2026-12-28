//! The icon in the menu bar, and its menu. It is the way back to a window that was closed.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use feedstone_core::settings::Language;
use serde::Deserialize;
use tauri::{
    AppHandle, Emitter, Listener, Manager, Runtime,
    async_runtime::spawn,
    image::Image,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};

use crate::{
    backend::{backend, lock},
    refresh::Which,
    texts,
    updates::Updates,
    window,
};

const ID: &str = "feedstone";

/// Black with transparency. macOS gives it the colour that the menu bar needs.
const ICON: Image<'_> = tauri::include_image!("./icons/tray.png");

/// The IDs of the items, apart from those of the menu bar.
const OPEN: &str = "icon-open";
const REFRESH: &str = "icon-refresh";
const PAUSE: &str = "icon-pause";
const RESTART: &str = "icon-restart";
const QUIT: &str = "icon-quit";

/// The part "tray" of the language files.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Texts {
    open: String,
    refresh: String,
    pause: String,
    restart: String,
    quit: String,
}

/// What the items depend on.
struct State {
    /// The code of the language.
    language: &'static str,
    is_playing: bool,
}

struct Entry {
    id: &'static str,
    text: String,
    is_enabled: bool,
}

/// All items, in their order. "Restart" is shown only when an update is ready. The words are ours and
/// never from a feed. `name` is that of the app, which tells feedstone and feedstone Dev apart.
fn entries(state: State, name: &str) -> Vec<Entry> {
    let texts: Texts = texts::part(state.language, "tray");
    let with_name = |text: String| text.replace("{{name}}", name);
    let entry = |id, text, is_enabled| Entry {
        id,
        text,
        is_enabled,
    };
    vec![
        entry(OPEN, with_name(texts.open), true),
        entry(REFRESH, texts.refresh, true),
        entry(PAUSE, texts.pause, state.is_playing),
        entry(RESTART, texts.restart, true),
        entry(QUIT, with_name(texts.quit), true),
    ]
}

/// The menu, once it was made. Its items are changed and never replaced, because it may be open.
struct Shown<R: Runtime> {
    menu: Menu<R>,
    /// All of them, in the order of `entries`.
    items: Vec<MenuItem<R>>,
}

pub struct Tray<R: Runtime> {
    language: Mutex<&'static str>,
    is_playing: AtomicBool,
    /// Whether the window may hide, because the icon is in the menu bar. Tests say so without one.
    has_icon: AtomicBool,
    shown: Mutex<Option<Shown<R>>>,
}

impl<R: Runtime> Default for Tray<R> {
    fn default() -> Self {
        Tray {
            language: Mutex::new(texts::current(Language::Auto)),
            is_playing: AtomicBool::default(),
            has_icon: AtomicBool::default(),
            shown: Mutex::default(),
        }
    }
}

/// Puts the icon in the menu bar. A click opens its menu, the same on every system. Call it on the
/// main thread, once the app runs.
pub fn start<R: Runtime>(app: &AppHandle<R>, language: Language) -> tauri::Result<()> {
    let menu = menu(app, language)?;
    TrayIconBuilder::with_id(ID)
        .icon_templated(ICON)
        .tooltip(&app.package_info().name)
        .menu(&menu)
        .show_menu_on_left_click(true)
        .build(app)?;
    icon_is_there(app);
    let handle = app.clone();
    app.listen("update-changed", move |_| update_soon(&handle));
    Ok(())
}

/// Notes that the icon is in the menu bar, so that the window may hide. Public for tests, which show
/// no icon.
pub fn icon_is_there<R: Runtime>(app: &AppHandle<R>) {
    let tray = app.state::<Tray<R>>();
    tray.has_icon.store(true, Ordering::SeqCst);
}

pub fn has_icon<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.state::<Tray<R>>().has_icon.load(Ordering::SeqCst)
}

/// Makes the menu of the icon. Public for its test, which shows no icon.
pub fn menu<R: Runtime>(app: &AppHandle<R>, language: Language) -> tauri::Result<Menu<R>> {
    let tray = app.state::<Tray<R>>();
    *lock(&tray.language) = texts::current(language);
    let menu = Menu::new(app)?;
    let mut items = vec![];
    for entry in entries(state(app), &app.package_info().name) {
        let item = MenuItem::with_id(app, entry.id, entry.text, entry.is_enabled, None::<&str>)?;
        if entry.id == RESTART {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }
        menu.append(&item)?;
        items.push(item);
    }
    let shown = Shown {
        menu: menu.clone(),
        items,
    };
    *lock(&tray.shown) = Some(shown);
    update(app)?;
    Ok(menu)
}

/// Shows the menu in the language chosen in the settings. Call it on the main thread.
pub fn translate<R: Runtime>(app: &AppHandle<R>, language: Language) -> tauri::Result<()> {
    *lock(&app.state::<Tray<R>>().language) = texts::current(language);
    update(app)
}

/// Whether something plays, which the menu can pause.
pub fn set_playing<R: Runtime>(app: &AppHandle<R>, is_playing: bool) {
    let tray = app.state::<Tray<R>>();
    tray.is_playing.store(is_playing, Ordering::SeqCst);
    update_soon(app);
}

fn state<R: Runtime>(app: &AppHandle<R>) -> State {
    let tray = app.state::<Tray<R>>();
    State {
        language: *lock(&tray.language),
        is_playing: tray.is_playing.load(Ordering::SeqCst),
    }
}

fn update_soon<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = update(&handle);
    });
}

/// Makes the menu say what is true now, if there is one.
fn update<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let tray = app.state::<Tray<R>>();
    let shown = lock(&tray.shown);
    let Some(Shown { menu, items }) = &*shown else {
        return Ok(());
    };
    let can_restart = app.state::<Updates>().info(app).ready.is_some();
    for (entry, item) in entries(state(app), &app.package_info().name)
        .iter()
        .zip(items)
    {
        item.set_text(&entry.text)?;
        item.set_enabled(entry.is_enabled)?;
        if entry.id == RESTART && can_restart != menu.get(RESTART).is_some() {
            if can_restart {
                // Before "Quit".
                menu.insert(item, menu.items()?.len() - 1)?;
            } else {
                menu.remove(item)?;
            }
        }
    }
    Ok(())
}

/// Does what was chosen. It runs on the main thread, so nothing here may wait.
pub fn chosen<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    match event.id().as_ref() {
        OPEN => {
            let _ = window::show(app);
        }
        REFRESH => {
            let app = app.clone();
            spawn(async move {
                // A feed that fails says so in the list of feeds.
                if let Ok(backend) = backend(&app) {
                    let _ = backend.refresh(Which::All).await;
                }
            });
        }
        // Only the player knows how.
        PAUSE => {
            let _ = app.emit("pause-chosen", ());
        }
        RESTART => {
            let app = app.clone();
            spawn(async move {
                // It answers only when it failed. The window offers the update too.
                let _ = app.state::<Updates>().restart(&app).await;
                let _ = window::show(&app);
            });
        }
        QUIT => app.exit(0),
        _ => {}
    }
}

/// Whether the app has an icon in the Dock, on macOS. Without one in the menu bar it stays there, or
/// nobody would find the app again.
pub fn set_in_dock<R: Runtime>(app: &AppHandle<R>, is_there: bool) {
    #[cfg(target_os = "macos")]
    if app.tray_by_id(ID).is_some() {
        use tauri::ActivationPolicy::{Accessory, Regular};
        let _ = app.set_activation_policy(if is_there { Regular } else { Accessory });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, is_there);
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use tauri::{App, test::MockRuntime};

    use super::*;
    use crate::window::tests::app_with_window;

    #[test]
    fn only_pause_waits_for_something_that_plays() {
        for is_playing in [false, true] {
            let state = State {
                language: "en",
                is_playing,
            };
            let entries = entries(state, "feedstone").into_iter();
            let entries: Vec<_> = entries.map(|entry| (entry.id, entry.is_enabled)).collect();
            let expected = [
                (OPEN, true),
                (REFRESH, true),
                (PAUSE, is_playing),
                (RESTART, true),
                (QUIT, true),
            ];
            assert_eq!(entries, expected);
        }
    }

    #[test]
    fn every_language_has_its_words_and_says_which_app_it_is() {
        let last = ["en", "es", "pt"].map(|language| {
            let state = State {
                language,
                is_playing: false,
            };
            let entries = entries(state, "feedstone Dev");
            for entry in &entries {
                assert!(!entry.text.is_empty() && !entry.text.contains("{{"));
            }
            entries.last().map(|entry| entry.text.clone())
        });
        let expected = [
            "Quit feedstone Dev",
            "Salir de feedstone Dev",
            "Encerrar feedstone Dev",
        ];
        assert_eq!(last, expected.map(|text| Some(text.to_owned())));
    }

    fn choose(app: &App<MockRuntime>, id: &str) {
        chosen(app.handle(), MenuEvent { id: id.into() });
    }

    #[test]
    fn pause_is_left_to_the_player() {
        let app = app_with_window();
        let (send, heard) = mpsc::channel();
        app.listen("pause-chosen", move |event| {
            send.send(event.payload().to_owned()).unwrap();
        });
        choose(&app, "something-else");
        assert!(heard.try_recv().is_err());
        choose(&app, PAUSE);
        assert_eq!(heard.try_recv().as_deref(), Ok("null"));
    }

    #[test]
    fn open_brings_the_window_back() {
        let app = app_with_window();
        window::hide(app.handle());
        assert!(!window::is_shown(app.handle()));
        choose(&app, OPEN);
        assert!(window::is_shown(app.handle()));
    }
}
