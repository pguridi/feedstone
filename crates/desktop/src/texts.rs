//! The texts that Rust shows itself, from the language files of the UI.

use feedstone_core::settings::Language;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The languages of the app, with their files.
const FILES: [(&str, &str); 3] = [
    ("en", include_str!("../../../ui/src/locales/en.json")),
    ("es", include_str!("../../../ui/src/locales/es.json")),
    ("pt", include_str!("../../../ui/src/locales/pt.json")),
];

/// The code of the language to use, with what the system says now.
pub fn current(language: Language) -> &'static str {
    code(language, sys_locale::get_locales())
}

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

/// One part of the file of a language, such as "menu".
pub fn part<T: DeserializeOwned>(code: &str, name: &str) -> T {
    let (_, file) = FILES
        .iter()
        .find(|(have, _)| *have == code)
        .expect("a language of the app");
    let mut file: Value = serde_json::from_str(file).expect("tests check the language files");
    serde_json::from_value(file[name].take()).expect("tests check the language files")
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
}
