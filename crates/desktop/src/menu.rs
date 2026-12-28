//! The macOS menu bar, in the language of the app.

use feedstone_core::settings::Language;
use serde::Deserialize;
use tauri::{
    AppHandle, Builder, Emitter, Manager, Runtime,
    menu::{
        AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem as Item, Submenu,
        WINDOW_SUBMENU_ID,
    },
};

use crate::{channel::Channel, window::MAIN};

/// The ID of "Check for updates".
const CHECK_UPDATES: &str = "check-updates";

/// The part "menu" of the language files.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Texts {
    about: String,
    check_updates: String,
    services: String,
    hide: String,
    hide_others: String,
    show_all: String,
    quit: String,
    edit: String,
    undo: String,
    redo: String,
    cut: String,
    copy: String,
    paste: String,
    select_all: String,
    window: String,
    minimize: String,
    zoom: String,
    full_screen: String,
    close_window: String,
}

/// The languages of the app, with their files.
const FILES: [(&str, &str); 3] = [
    ("en", include_str!("../../../ui/src/locales/en.json")),
    ("es", include_str!("../../../ui/src/locales/es.json")),
    ("pt", include_str!("../../../ui/src/locales/pt.json")),
];

/// The code of a language. `Auto` is the first system language that the app has, or English, as in
/// `resolveLanguage` in the UI.
fn code(language: Language, system: impl IntoIterator<Item = String>) -> &'static str {
    match language {
        Language::En => "en",
        Language::Es => "es",
        Language::Pt => "pt",
        Language::Auto => system
            .into_iter()
            .find_map(|tag| {
                let base = tag.split(['-', '_']).next()?.to_ascii_lowercase();
                FILES
                    .iter()
                    .map(|(code, _)| *code)
                    .find(|code| *code == base)
            })
            .unwrap_or("en"),
    }
}

fn texts(code: &str) -> Texts {
    #[derive(Deserialize)]
    struct File {
        menu: Texts,
    }
    let (_, file) = FILES
        .iter()
        .find(|(have, _)| *have == code)
        .expect("a language of the app");
    let file: File = serde_json::from_str(file).expect("tests check the language files");
    file.menu
}

/// Adds the menu bar to the app on macOS. The app must be built on the main thread.
pub fn with_menu<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    if cfg!(target_os = "macos") {
        builder.menu(|app| menu(app, code(Language::Auto, sys_locale::get_locales())))
    } else {
        builder
    }
}

/// Shows the menu bar, if there is one, in the language chosen in the settings.
pub fn translate<R: Runtime>(app: &AppHandle<R>, language: Language) -> tauri::Result<()> {
    let code = code(language, sys_locale::get_locales());
    if app.menu().is_some_and(|shown| shown.id() != code) {
        app.set_menu(menu(app, code)?)?;
    }
    Ok(())
}

/// The UI does what was chosen, because it shows how that goes.
pub fn chosen<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    if event.id() != CHECK_UPDATES {
        return;
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit("check-updates-chosen", ());
}

/// Mostly standard items: the system gives them their shortcuts and does the work. The ID of the menu
/// is the code of its language.
fn menu<R: Runtime>(app: &AppHandle<R>, code: &str) -> tauri::Result<Menu<R>> {
    let texts = texts(code);
    let name = &app.package_info().name;
    let about = AboutMetadata {
        name: Some(name.clone()),
        version: Some(app.package_info().version.to_string()),
        copyright: app.config().bundle.copyright.clone(),
        ..Default::default()
    };
    let line = || Item::separator(app);
    let app_menu = Submenu::with_items(
        app,
        name,
        true,
        &[
            &Item::about(app, Some(&texts.about), Some(about))?,
            &line()?,
            &Item::services(app, Some(&texts.services))?,
            &line()?,
            &Item::hide(app, Some(&texts.hide))?,
            &Item::hide_others(app, Some(&texts.hide_others))?,
            &Item::show_all(app, Some(&texts.show_all))?,
            &line()?,
            &Item::quit(app, Some(&texts.quit))?,
        ],
    )?;
    if Channel::of(app.config()).has_updates() {
        let check =
            MenuItem::with_id(app, CHECK_UPDATES, &texts.check_updates, true, None::<&str>)?;
        app_menu.insert(&check, 1)?;
    }
    let edit = Submenu::with_items(
        app,
        &texts.edit,
        true,
        &[
            &Item::undo(app, Some(&texts.undo))?,
            &Item::redo(app, Some(&texts.redo))?,
            &line()?,
            &Item::cut(app, Some(&texts.cut))?,
            &Item::copy(app, Some(&texts.copy))?,
            &Item::paste(app, Some(&texts.paste))?,
            &Item::select_all(app, Some(&texts.select_all))?,
        ],
    )?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        &texts.window,
        true,
        &[
            &Item::minimize(app, Some(&texts.minimize))?,
            &Item::maximize(app, Some(&texts.zoom))?,
            &Item::fullscreen(app, Some(&texts.full_screen))?,
            &line()?,
            &Item::close_window(app, Some(&texts.close_window))?,
        ],
    )?;
    Menu::with_id_and_items(app, code, &[&app_menu, &edit, &window])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(tags: &[&str]) -> Vec<String> {
        tags.iter().map(ToString::to_string).collect()
    }

    /// The same cases as in `ui/src/i18n.test.ts`: the menu and the window must agree.
    #[test]
    fn the_language_is_chosen_like_in_the_ui() {
        let cases: [(&[&str], &str); 6] = [
            (&["pt-PT", "en"], "pt"),
            (&["fr-FR", "es-AR", "en"], "es"),
            (&["EN-gb"], "en"),
            (&["fr", "ja"], "en"),
            (&["est"], "en"),
            (&[], "en"),
        ];
        for (tags, expected) in cases {
            assert_eq!(code(Language::Auto, system(tags)), expected, "{tags:?}");
        }
        assert_eq!(code(Language::Pt, system(&["es"])), "pt");
    }

    #[test]
    fn every_language_has_the_texts() {
        let edit = ["en", "es", "pt"].map(|code| texts(code).edit);
        assert_eq!(edit, ["Edit", "Edición", "Editar"]);
    }
}
