//! The macOS menu bar, in the language of the app.

use serde::Deserialize;
use tauri::{
    AppHandle, Builder, Runtime,
    menu::{AboutMetadata, Menu, PredefinedMenuItem as Item, Submenu, WINDOW_SUBMENU_ID},
};

use crate::api::Language;

/// The part "menu" of the language files.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Texts {
    about: String,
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

impl Texts {
    /// With `Auto`, the first system language that the app has, or English. The UI does the same in
    /// `resolveLanguage`.
    fn new(language: Language, system: impl IntoIterator<Item = String>) -> Self {
        match language {
            Language::En => Self::of("en"),
            Language::Es => Self::of("es"),
            Language::Pt => Self::of("pt"),
            Language::Auto => {
                let bases = system.into_iter().filter_map(|tag| {
                    let base = tag.split(['-', '_']).next()?.to_ascii_lowercase();
                    ["en", "es", "pt"].into_iter().find(|have| *have == base)
                });
                Self::of(bases.into_iter().next().unwrap_or("en"))
            }
        }
    }

    fn of(language: &str) -> Self {
        #[derive(Deserialize)]
        struct File {
            menu: Texts,
        }
        let file = match language {
            "es" => include_str!("../../../ui/src/locales/es.json"),
            "pt" => include_str!("../../../ui/src/locales/pt.json"),
            _ => include_str!("../../../ui/src/locales/en.json"),
        };
        let file: File = serde_json::from_str(file).expect("tests check the language files");
        file.menu
    }
}

/// Adds the menu bar to the app on macOS. The app must be built on the main thread.
pub fn with_menu<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    if cfg!(target_os = "macos") {
        builder.menu(|app| menu(app, &Texts::new(Language::Auto, sys_locale::get_locales())))
    } else {
        builder
    }
}

/// Shows the menu bar, if there is one, in the language chosen in the settings.
pub fn translate<R: Runtime>(app: &AppHandle<R>, language: Language) -> tauri::Result<()> {
    if app.menu().is_some() {
        app.set_menu(menu(app, &Texts::new(language, sys_locale::get_locales()))?)?;
    }
    Ok(())
}

/// Only standard items: the system gives them their shortcuts and does the work.
fn menu<R: Runtime>(app: &AppHandle<R>, texts: &Texts) -> tauri::Result<Menu<R>> {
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
    Menu::with_items(app, &[&app_menu, &edit, &window])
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
            let texts = Texts::new(Language::Auto, system(tags));
            assert_eq!(texts.edit, Texts::of(expected).edit, "{tags:?}");
        }
        let chosen = Texts::new(Language::Pt, system(&["es"]));
        assert_eq!(chosen.edit, "Editar");
        assert_eq!(chosen.window, "Janela");
    }
}
