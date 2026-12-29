//! The dialogs of the system: they ask for a file, or for a decision that nothing in the window can
//! make for the user.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use feedstone_core::{extract::metadata::plain, settings::Settings};
use serde::Deserialize;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, FileDialogBuilder, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

#[cfg(target_os = "macos")]
use crate::alert;
use crate::{
    api::ErrorCode,
    backend::{backend, lock},
    texts,
    window::MAIN,
};

/// Each waits for the user, so none may be called on the main thread.
pub trait Dialogs: Send + Sync {
    /// The file to import. `None` when the user cancels.
    fn pick_opml(&self) -> Option<PathBuf>;
    /// Where to write an export. `None` when the user cancels.
    fn save_opml(&self) -> Option<PathBuf>;
    /// Whether the user agrees. Everything but the button that says so is a no.
    fn confirm(&self, question: Question) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// To connect to this place on a private network, for one feed.
    AllowAddress { host: String, port: u16 },
    /// To write the addresses of so many private feeds into a file.
    ExportPrivate { count: u32 },
    /// To send the password to a sync server, and from then on what is read there. `address` is the whole
    /// one, as the user typed it.
    ConnectServer { address: String, is_encrypted: bool },
    /// To send the key and later articles to this AI. `address` is the whole one.
    ConnectAi {
        address: String,
        has_key: bool,
        /// Whether it is one of the providers that the app knows, where the account of the user pays.
        is_known: bool,
        /// Whether it is on this computer, where private feeds need no permission.
        is_here: bool,
        is_encrypted: bool,
    },
    /// To send new articles without asking each time.
    AutomaticAi(Reader),
    /// The same, when another connection or model is to do it.
    ChangeAi(Reader),
    /// To let every AI read a private feed.
    AllowFeedAi { name: String },
    /// In billionths of a dollar for a month.
    RaiseAiDollars { limit: u64 },
    /// In tokens for a month. `None` takes the limit away.
    RaiseAiTokens { address: String, limit: Option<u64> },
    /// To send one request above the limit, which uses at most this.
    PassAiLimit { tokens: u64, cost: Option<u64> },
}

/// Who would get articles. The names are as they came: [`Texts::show`] cleans them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    pub address: String,
    /// `None` for "Auto".
    pub model: Option<String>,
    /// The private feeds whose articles go along.
    pub private_feeds: Vec<String>,
    /// How many others stay out.
    pub left_out: usize,
}

/// The longest name of a feed or a model in a question, in characters. The rest of it is cut.
const MAX_NAME: usize = 60;
/// How many feeds a question names.
const MAX_FEEDS: usize = 5;

/// How long no question is asked after a refusal.
const REST: Duration = Duration::from_secs(5);

/// Lets nothing ask the user right after a refusal. Otherwise a broken window could ask until they give in.
#[derive(Default)]
pub struct Rest(Mutex<Option<Instant>>);

impl Rest {
    /// Does what asks the user, or gives `TooSoon` without it. Only one runs at a time, so of many at once
    /// the first refusal counts for all.
    pub fn ask<T>(
        &self,
        ask: impl FnOnce() -> T,
        is_refused: impl FnOnce(&T) -> bool,
    ) -> Result<T, ErrorCode> {
        let mut refused = lock(&self.0);
        if refused.is_some_and(|at| at.elapsed() < REST) {
            return Err(ErrorCode::TooSoon);
        }
        let answer = ask();
        // From the answer on, because the user may take long.
        *refused = is_refused(&answer).then(Instant::now);
        Ok(answer)
    }

    /// Ends the pause, because the user did what shows that nothing is refused any more.
    pub fn end(&self) {
        *lock(&self.0) = None;
    }
}

/// The dialogs, with a rest after each refusal.
pub struct Patient {
    dialogs: Arc<dyn Dialogs>,
    rest: Rest,
}

impl Patient {
    pub fn new(dialogs: Arc<dyn Dialogs>) -> Self {
        Patient {
            dialogs,
            rest: Rest::default(),
        }
    }

    pub fn pick_opml(&self) -> Option<PathBuf> {
        self.dialogs.pick_opml()
    }

    pub fn save_opml(&self) -> Option<PathBuf> {
        self.dialogs.save_opml()
    }

    /// Whether the user agrees, or `TooSoon` when they were not asked.
    pub fn confirm(&self, question: Question) -> Result<bool, ErrorCode> {
        self.rest
            .ask(|| self.dialogs.confirm(question), |agrees| !agrees)
    }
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
    do_not_allow: String,
    export_private: String,
    export_private_feed: String,
    export_private_feeds: String,
    export: String,
    do_not_export: String,
    connect_server: String,
    connect_server_text: String,
    connect_server_http: String,
    connect: String,
    do_not_connect: String,
    connect_ai: String,
    connect_ai_text: String,
    connect_ai_here: String,
    connect_ai_key: String,
    connect_ai_paid: String,
    connect_ai_http: String,
    automatic_ai: String,
    automatic_ai_text: String,
    automatic_yes: String,
    change_ai: String,
    change_ai_text: String,
    change_yes: String,
    ai_model: String,
    ai_model_auto: String,
    ai_private_feeds: String,
    ai_more_feed: String,
    ai_more_feeds: String,
    ai_left_out_feed: String,
    ai_left_out_feeds: String,
    allow_feed_ai: String,
    allow_feed_ai_text: String,
    raise_ai_limit: String,
    raise_ai_dollars_text: String,
    raise_ai_tokens_text: String,
    raise_ai_no_limit_text: String,
    raise_yes: String,
    pass_ai_limit: String,
    pass_ai_limit_cost: String,
    pass_ai_limit_tokens: String,
    pass_yes: String,
    keep_as_it_is: String,
    decimal_point: String,
    cancel: String,
}

/// What a question shows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub title: String,
    pub text: String,
    pub yes: String,
    pub no: String,
    /// Another no, for `through_plugin`.
    other_no: String,
}

impl Texts {
    fn of(code: &str) -> Texts {
        texts::part(code, "dialogs")
    }

    fn show(self, question: &Question) -> Shown {
        let (title, text, yes, other_no) = match question {
            Question::AllowAddress { host, port } => {
                let text = self
                    .allow_address_text
                    .replace("{{port}}", &port.to_string());
                let text = text.replace("{{host}}", host);
                (self.allow_address, text, self.allow, self.do_not_allow)
            }
            Question::ExportPrivate { count } => {
                let text = if *count == 1 {
                    self.export_private_feed
                } else {
                    self.export_private_feeds
                };
                let text = text.replace("{{count}}", &count.to_string());
                (self.export_private, text, self.export, self.do_not_export)
            }
            Question::ConnectServer {
                address,
                is_encrypted,
            } => {
                let text = match is_encrypted {
                    true => self.connect_server_text,
                    false => format!(
                        "{}\n\n{}",
                        self.connect_server_text, self.connect_server_http
                    ),
                };
                let text = text.replace("{{address}}", address);
                (self.connect_server, text, self.connect, self.do_not_connect)
            }
            Question::ConnectAi {
                address,
                has_key,
                is_known,
                is_here,
                is_encrypted,
            } => {
                let first = match is_here {
                    true => self.connect_ai_here,
                    false => self.connect_ai_text,
                };
                let mut text = first.replace("{{address}}", address);
                for (part, is_true) in [
                    (self.connect_ai_key, *has_key),
                    (self.connect_ai_paid, *is_known),
                    // What stays on this computer passes no network.
                    (self.connect_ai_http, !is_encrypted && !is_here),
                ] {
                    if is_true {
                        text += &format!("\n\n{part}");
                    }
                }
                (self.connect_ai, text, self.connect, self.do_not_connect)
            }
            Question::AutomaticAi(reader) => (
                self.automatic_ai.clone(),
                self.reader(&self.automatic_ai_text, reader),
                self.automatic_yes,
                self.keep_as_it_is,
            ),
            Question::ChangeAi(reader) => (
                self.change_ai.clone(),
                self.reader(&self.change_ai_text, reader),
                self.change_yes,
                self.keep_as_it_is,
            ),
            Question::AllowFeedAi { name } => {
                let text = format!("{}\n{}", self.allow_feed_ai_text, line(name));
                (self.allow_feed_ai, text, self.allow, self.do_not_allow)
            }
            Question::RaiseAiDollars { limit } => {
                let cost = dollars(*limit, &self.decimal_point);
                let text = self.raise_ai_dollars_text.replace("{{cost}}", &cost);
                (
                    self.raise_ai_limit,
                    text,
                    self.raise_yes,
                    self.keep_as_it_is,
                )
            }
            Question::RaiseAiTokens { address, limit } => {
                let text = match limit {
                    Some(limit) => self
                        .raise_ai_tokens_text
                        .replace("{{tokens}}", &grouped(*limit)),
                    None => self.raise_ai_no_limit_text,
                };
                let text = text.replace("{{address}}", address);
                (
                    self.raise_ai_limit,
                    text,
                    self.raise_yes,
                    self.keep_as_it_is,
                )
            }
            Question::PassAiLimit { tokens, cost } => {
                let text = match cost {
                    Some(cost) => {
                        let cost = dollars(*cost, &self.decimal_point);
                        self.pass_ai_limit_cost.replace("{{cost}}", &cost)
                    }
                    None => self
                        .pass_ai_limit_tokens
                        .replace("{{tokens}}", &grouped(*tokens)),
                };
                (self.pass_ai_limit, text, self.pass_yes, self.keep_as_it_is)
            }
        };
        Shown {
            title,
            text,
            yes,
            no: self.cancel,
            other_no,
        }
    }
}

impl Texts {
    /// Who gets the articles, with the names of others each on a line of its own after our sentences.
    fn reader(&self, text: &str, reader: &Reader) -> String {
        let count = |one: &str, other: &str, count: usize| match count {
            1 => one.to_owned(),
            _ => other.replace("{{count}}", &count.to_string()),
        };
        let mut text = text.replace("{{address}}", &reader.address);
        text += &format!("\n\n{}\n", self.ai_model);
        text += &match &reader.model {
            Some(model) => line(model),
            None => self.ai_model_auto.clone(),
        };
        let feeds = &reader.private_feeds;
        if !feeds.is_empty() {
            text += &format!("\n\n{}", self.ai_private_feeds);
            for name in feeds.iter().take(MAX_FEEDS) {
                text += &format!("\n{}", line(name));
            }
            if let more @ 1.. = feeds.len().saturating_sub(MAX_FEEDS) {
                let more = count(&self.ai_more_feed, &self.ai_more_feeds, more);
                text += &format!("\n{more}");
            }
        }
        if reader.left_out > 0 {
            let left_out = count(
                &self.ai_left_out_feed,
                &self.ai_left_out_feeds,
                reader.left_out,
            );
            text += &format!("\n\n{left_out}");
        }
        text
    }
}

/// A name that others chose, as a line of its own. It cannot begin a new line, hide a part or turn the text around, and
/// the mark in front shows that it is no sentence of ours.
fn line(name: &str) -> String {
    let Some(mut shown) = plain(name, MAX_NAME + 1) else {
        return "• …".to_owned();
    };
    if let Some((end, _)) = shown.char_indices().nth(MAX_NAME) {
        shown.truncate(end);
        shown.push('…');
    }
    format!("• “{shown}”")
}

/// Billionths of a dollar with two decimals, never less than they are.
fn dollars(billionths: u64, point: &str) -> String {
    let cents = billionths.div_ceil(10_000_000);
    format!("{}{point}{:02}", grouped(cents / 100), cents % 100)
}

/// A number whose thousands stand apart. A thin space is read the same in every language.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut shown = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            shown.push('\u{202f}');
        }
        shown.push(digit);
    }
    shown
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
        let Some(window) = self.0.get_webview_window(MAIN) else {
            return false;
        };
        let shown = self.texts().show(&question);
        #[cfg(target_os = "macos")]
        return alert::ask(&window, shown);
        #[cfg(not(target_os = "macos"))]
        return through_plugin(&window, shown);
    }
}

/// Asks on Windows and Linux. Three buttons, because of two the plugin gives the second one as the
/// answer when the dialog is closed. The first one is the default, and the third one is what Escape and
/// closing give.
#[cfg_attr(target_os = "macos", expect(dead_code, reason = "see `alert`"))]
fn through_plugin<R: Runtime>(window: &WebviewWindow<R>, shown: Shown) -> bool {
    let dialog = window.dialog().message(&shown.text).title(&shown.title);
    let dialog = dialog.kind(MessageDialogKind::Warning).parent(window);
    let answer = dialog.buttons(buttons(&shown)).blocking_show_with_result();
    is_yes(&answer, &shown)
}

fn buttons(shown: &Shown) -> MessageDialogButtons {
    let [first, second, third] = [&shown.other_no, &shown.yes, &shown.no].map(String::clone);
    MessageDialogButtons::YesNoCancelCustom(first, second, third)
}

/// Only the text of the button itself. The names of the answers belong to the places of the buttons, so
/// here even `Yes` and `Ok` are none.
fn is_yes(answer: &MessageDialogResult, shown: &Shown) -> bool {
    matches!(answer, MessageDialogResult::Custom(text) if *text == shown.yes)
}

/// The alert of a question as macOS shows it. Public only for the test of its keys, which needs the main
/// thread and so a program of its own.
#[cfg(target_os = "macos")]
pub fn alert_of(
    question: &Question,
    language: &str,
    main: objc2::MainThreadMarker,
) -> objc2::rc::Retained<objc2_app_kit::NSAlert> {
    alert::alert(&Texts::of(language).show(question), main)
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
            let [safe, open] = [true, false].map(|is_encrypted| {
                let address = "http://nas.local:8080/api/greader.php".to_owned();
                let shown = shown(&Question::ConnectServer {
                    address,
                    is_encrypted,
                });
                assert!(shown.text.contains("http://nas.local:8080/api/greader.php"));
                shown.text
            });
            // Without encryption it says so, and that Tailscale counts as home.
            assert!(
                open.starts_with(&safe) && open.contains("Tailscale"),
                "{open}"
            );
            assert!(!safe.contains("Tailscale"), "{safe}");
            for text in [text, one, many, safe, open] {
                assert!(!text.contains("{{"), "{text}");
            }
        }
    }

    fn reader(names: &[&str], left_out: usize) -> Reader {
        Reader {
            address: "https://ai.example/v1".into(),
            model: Some("a-model".into()),
            private_feeds: names.iter().map(|name| (*name).to_owned()).collect(),
            left_out,
        }
    }

    fn questions_of_ai() -> Vec<Question> {
        let address = || "https://ai.example/v1".to_owned();
        let connect = |has_key, is_known, is_here, is_encrypted| Question::ConnectAi {
            address: address(),
            has_key,
            is_known,
            is_here,
            is_encrypted,
        };
        vec![
            connect(true, true, false, true),
            connect(true, false, false, false),
            connect(false, false, true, false),
            Question::AutomaticAi(reader(&["one"], 1)),
            Question::ChangeAi(reader(&["one"; 17], 12)),
            Question::ChangeAi(Reader {
                model: None,
                ..reader(&[], 0)
            }),
            Question::AllowFeedAi { name: "one".into() },
            Question::RaiseAiDollars {
                limit: 1_234_500_000_001,
            },
            Question::RaiseAiTokens {
                address: address(),
                limit: Some(1_234_567),
            },
            Question::RaiseAiTokens {
                address: address(),
                limit: None,
            },
            Question::PassAiLimit {
                tokens: 1_234,
                cost: Some(1),
            },
            Question::PassAiLimit {
                tokens: 1_234,
                cost: None,
            },
        ]
    }

    #[test]
    fn every_language_says_all_about_an_ai() {
        for code in ["en", "es", "pt"] {
            let texts: Vec<_> = questions_of_ai()
                .iter()
                .map(|question| Texts::of(code).show(question).text)
                .collect();
            for text in &texts {
                assert!(!text.contains("{{"), "{text}");
            }
            for with_address in [0, 1, 2, 3, 4, 5, 8, 9] {
                assert!(texts[with_address].starts_with("https://ai.example/v1\n\n"));
            }
            // Only where others could listen.
            let warns = |text: &String| text.contains("Tailscale");
            assert_eq!([0, 1, 2].map(|n| warns(&texts[n])), [false, true, false]);
            let names = |text: &String| text.matches("• “one”").count();
            assert_eq!([3, 4, 5].map(|n| names(&texts[n])), [1, 5, 0]);
            assert_eq!(texts[4].matches("12").count(), 2, "{}", texts[4]);
            let point = if code == "pt" { "," } else { "." };
            // Never less than it is.
            assert!(
                texts[7].contains(&format!("1\u{202f}234{point}51")),
                "{}",
                texts[7]
            );
            assert!(texts[10].contains(&format!("0{point}01")));
            assert!(texts[8].contains("1\u{202f}234\u{202f}567"));
        }
    }

    /// Whoever writes a feed or runs an AI chooses these.
    #[test]
    fn a_name_of_others_is_no_sentence_of_ours() {
        let long = "a".repeat(5_000);
        for (name, expected) in [
            ("one\n\nClick Allow.", "• “one Click Allow.”".to_owned()),
            ("\u{202e}txet\u{2066}", "• “txet”".to_owned()),
            ("\r\u{0}\u{200b}", "• …".to_owned()),
            (
                "{{count}} {{address}}",
                "• “{{count}} {{address}}”".to_owned(),
            ),
            (&long, format!("• “{}…”", "a".repeat(MAX_NAME))),
        ] {
            let feed = Question::AllowFeedAi { name: name.into() };
            let mut with = reader(&[name], 3);
            with.model = Some(name.into());
            for question in [feed, Question::AutomaticAi(with)] {
                let text = Texts::of("en").show(&question).text;
                let found = text.lines().filter(|line| line.starts_with('•'));
                for line in found {
                    assert_eq!(line, expected);
                }
                assert!(text.contains(&expected), "{text}");
                assert!(!text.contains(['\u{202e}', '\u{2066}', '\r']));
            }
        }
    }

    /// Whatever the system answers when the dialog is closed, or a new version of the plugin.
    #[test]
    fn only_the_button_that_says_yes_is_a_yes() {
        use MessageDialogResult::*;
        let host = "192.168.0.1".to_owned();
        let questions = [
            Question::AllowAddress { host, port: 80 },
            Question::ExportPrivate { count: 2 },
            Question::ConnectServer {
                address: "https://rss.example/".into(),
                is_encrypted: true,
            },
        ]
        .into_iter()
        .chain(questions_of_ai())
        .collect::<Vec<_>>();
        for (code, question) in ["en", "es", "pt"]
            .iter()
            .flat_map(|code| questions.iter().map(move |question| (code, question)))
        {
            let shown = Texts::of(code).show(question);
            let MessageDialogButtons::YesNoCancelCustom(first, second, third) = buttons(&shown)
            else {
                panic!("closing must have an answer of its own");
            };
            assert_eq!([&second, &third], [&shown.yes, &shown.no], "{code}");
            assert!(is_yes(&Custom(second), &shown), "{code}");
            for no in [
                Custom(first),
                Custom(third),
                Custom("".into()),
                Yes,
                No,
                Ok,
                Cancel,
            ] {
                assert!(!is_yes(&no, &shown), "{code}: {no:?}");
            }
        }
    }

    #[test]
    fn after_a_refusal_nothing_is_asked_for_a_while() {
        struct Person {
            agrees: AtomicBool,
            asked: AtomicUsize,
        }
        impl Dialogs for Person {
            fn pick_opml(&self) -> Option<PathBuf> {
                Some("in".into())
            }
            fn save_opml(&self) -> Option<PathBuf> {
                Some("out".into())
            }
            fn confirm(&self, _: Question) -> bool {
                self.asked.fetch_add(1, Ordering::SeqCst);
                self.agrees.load(Ordering::SeqCst)
            }
        }
        let person = Arc::new(Person {
            agrees: false.into(),
            asked: 0.into(),
        });
        let dialogs = Patient::new(person.clone());
        let ask = |count| {
            let agrees = dialogs.confirm(Question::ExportPrivate { count });
            (agrees, person.asked.load(Ordering::SeqCst))
        };
        assert_eq!(ask(1), (Ok(false), 1));
        person.agrees.store(true, Ordering::SeqCst);
        // A refusal that is never over while this runs, however slow the computer is.
        *lock(&dialogs.rest.0) = Some(Instant::now() + REST);
        let too_soon = (Err(ErrorCode::TooSoon), 1);
        assert_eq!([ask(1), ask(2)], [too_soon; 2]);
        // Files are no questions.
        assert!(dialogs.pick_opml().is_some() && dialogs.save_opml().is_some());
        *lock(&dialogs.rest.0) = Instant::now().checked_sub(REST);
        assert_eq!(ask(1), (Ok(true), 2));
        // After a yes the next one is asked at once.
        assert_eq!(ask(1), (Ok(true), 3));
    }
}
