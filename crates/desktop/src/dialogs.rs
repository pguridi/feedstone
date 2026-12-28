//! The dialogs of the system: they ask for a file, or for a decision that nothing in the window can
//! make for the user.

use std::path::PathBuf;

use feedstone_core::settings::Settings;
use serde::Deserialize;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, MessageDialogButtons, MessageDialogKind};

use crate::{backend::backend, texts, window::MAIN};

/// Each waits for the user, so none may be called on the main thread.
pub trait Dialogs: Send + Sync {
    /// The file to import. `None` when the user cancels.
    fn pick_opml(&self) -> Option<PathBuf>;
    /// Where to write an export. `None` when the user cancels.
    fn save_opml(&self) -> Option<PathBuf>;
    /// Whether the user agrees.
    fn confirm(&self, question: Question) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// To connect to this place on a private network, for one feed.
    AllowAddress { host: String, port: u16 },
    /// To write the addresses of so many private feeds into a file.
    ExportPrivate { count: u32 },
}

/// The real ones, over the main window and in the language of the app.
pub struct Native<R: Runtime>(pub AppHandle<R>);

/// The part "dialogs" of the language files.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Texts {
    pick: String,
    save: String,
    file_type: String,
    allow_address: String,
    allow_address_text: String,
    allow: String,
    export_private: String,
    export_private_feed: String,
    export_private_feeds: String,
    export: String,
    cancel: String,
}

/// What a question shows.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    title: String,
    text: String,
    yes: String,
    no: String,
}

impl Texts {
    fn of(code: &str) -> Texts {
        texts::part(code, "dialogs")
    }

    fn show(self, question: &Question) -> Shown {
        let (title, text, yes) = match question {
            Question::AllowAddress { host, port } => {
                let text = self
                    .allow_address_text
                    .replace("{{port}}", &port.to_string());
                let text = text.replace("{{host}}", host);
                (self.allow_address, text, self.allow)
            }
            Question::ExportPrivate { count } => {
                let text = if *count == 1 {
                    self.export_private_feed
                } else {
                    self.export_private_feeds
                };
                let text = text.replace("{{count}}", &count.to_string());
                (self.export_private, text, self.export)
            }
        };
        Shown {
            title,
            text,
            yes,
            no: self.cancel,
        }
    }
}

impl<R: Runtime> Native<R> {
    fn texts(&self) -> Texts {
        let settings = backend(&self.0).and_then(|backend| Ok(backend.store.settings()?));
        let settings: Settings = settings.unwrap_or_default();
        Texts::of(texts::current(settings.language))
    }

    fn file(&self, title: &str, file_type: &str) -> FileDialogBuilder<R> {
        let dialog = self.0.dialog().file().set_title(title);
        let dialog = dialog.add_filter(file_type, &["opml", "xml"]);
        match self.0.get_webview_window(MAIN) {
            Some(window) => dialog.set_parent(&window),
            None => dialog,
        }
    }
}

impl<R: Runtime> Dialogs for Native<R> {
    fn pick_opml(&self) -> Option<PathBuf> {
        let texts = self.texts();
        let dialog = self.file(&texts.pick, &texts.file_type);
        dialog.blocking_pick_file()?.into_path().ok()
    }

    fn save_opml(&self) -> Option<PathBuf> {
        let texts = self.texts();
        let dialog = self.file(&texts.save, &texts.file_type);
        let dialog = dialog.set_file_name("feedstone.opml");
        dialog.blocking_save_file()?.into_path().ok()
    }

    fn confirm(&self, question: Question) -> bool {
        let Shown {
            title,
            text,
            yes,
            no,
        } = self.texts().show(&question);
        let dialog = self.0.dialog().message(text).title(title);
        let dialog = dialog
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(yes, no));
        let dialog = match self.0.get_webview_window(MAIN) {
            Some(window) => dialog.parent(&window),
            None => dialog,
        };
        dialog.blocking_show()
    }
}

/// For tests that ask nothing.
#[cfg(test)]
pub struct Nobody;

#[cfg(test)]
impl Dialogs for Nobody {
    fn pick_opml(&self) -> Option<PathBuf> {
        None
    }

    fn save_opml(&self) -> Option<PathBuf> {
        None
    }

    fn confirm(&self, _: Question) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_says_what_is_asked() {
        let address = Question::AllowAddress {
            host: "[::1]".into(),
            port: 8080,
        };
        for code in ["en", "es", "pt"] {
            let shown = |question: &Question| Texts::of(code).show(question);
            let text = shown(&address).text;
            assert!(text.contains("[::1]") && text.contains("8080"), "{text}");
            let [one, many] = [1, 1234].map(|count| shown(&Question::ExportPrivate { count }).text);
            assert!(one.contains('1') && many.contains("1234"), "{one} {many}");
            assert_ne!(one.replace('1', "1234"), many);
            for text in [text, one, many] {
                assert!(!text.contains("{{"), "{text}");
            }
        }
    }
}
