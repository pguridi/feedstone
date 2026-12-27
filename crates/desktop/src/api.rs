//! The types the UI and Rust share. `ui/src/api/types.ts` is generated from them.

use feedstone_core::{
    blocks::Block, fetch::FetchError, pipeline::PipelineError, store::StoreError,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use ts_rs::TS;

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct Home {
    pub priority: Vec<Card>,
    pub rest: Vec<Card>,
    /// Where the next page of `rest` starts.
    pub next: Option<String>,
    pub can_show_more: bool,
}

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Page {
    pub items: Vec<Card>,
    pub next: Option<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Card {
    pub id: String,
    pub title: String,
    pub site: String,
    pub author: Option<String>,
    pub date: String,
    pub tags: Vec<String>,
    pub read: bool,
    pub saved: bool,
    pub reason: Option<Reason>,
}

/// Why an article is in Priority.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "code", rename_all = "snake_case")]
#[allow(dead_code)] // Until Home picks articles.
pub enum Reason {
    ImportantFeed,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct ArticleView {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub site: String,
    pub url: Option<String>,
    /// A time, or only a day such as `2026-12-27` when the source gave no exact time.
    pub published: Option<String>,
    /// Like `published`.
    pub updated: Option<String>,
    pub language: Option<String>,
    pub tags: Vec<String>,
    pub word_count: u32,
    pub saved: bool,
    pub done: bool,
    pub is_excerpt: bool,
    /// Why the page of the article could not be loaded. `null` while it loads and after it did.
    pub page_error: Option<ErrorCode>,
    pub blocks: Vec<Block>,
    /// Each distinct address once. The UI opens a link by its position here.
    pub links: Vec<String>,
    /// Each distinct address once. The UI loads an image by its position here.
    pub images: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct FeedInfo {
    pub id: String,
    pub title: String,
    pub site: Option<String>,
    pub important: bool,
    pub unread: u32,
    pub last_error: Option<ErrorCode>,
}

// The limits of the reader settings. The UI gets them as `readerLimits`.
const SIZE: (f64, f64) = (14.0, 26.0);
const WIDTH: (f64, f64) = (48.0, 90.0);
const SPACING: (f64, f64) = (1.3, 2.0);

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Settings {
    #[cfg_attr(test, ts(inline))]
    pub language: Language,
    #[cfg_attr(test, ts(inline))]
    pub theme: Theme,
    #[cfg_attr(test, ts(inline))]
    pub layout: Layout,
    #[cfg_attr(test, ts(inline))]
    pub reader: ReaderSettings,
}

impl Settings {
    pub fn clamped(mut self) -> Self {
        let reader = &mut self.reader;
        reader.size = reader.size.clamp(SIZE.0, SIZE.1);
        reader.width = reader.width.clamp(WIDTH.0, WIDTH.1);
        reader.spacing = reader.spacing.clamp(SPACING.0, SPACING.1);
        self
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Auto,
    En,
    Es,
    Pt,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    OneList,
    ThreePanes,
}

#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct ReaderSettings {
    #[cfg_attr(test, ts(inline))]
    pub font: Font,
    /// In pixels.
    pub size: f64,
    /// In characters.
    pub width: f64,
    /// Line height.
    pub spacing: f64,
    #[cfg_attr(test, ts(inline))]
    pub background: Background,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            font: Font::default(),
            size: 18.0,
            width: 66.0,
            spacing: 1.6,
            background: Background::default(),
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Font {
    #[default]
    Serif,
    SerifAlt,
    Sans,
    Mono,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    Auto,
    White,
    Sepia,
    Night,
}

/// Why a command failed. The UI has a text for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotAFeed,
    InvalidLink,
    BlockedAddress,
    NotFound,
    Network,
    Timeout,
    TooLarge,
    Refused,
    Server,
    Storage,
    /// Anything else, such as a call that Tauri itself refuses.
    Unknown,
}

impl From<FetchError> for ErrorCode {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::BlockedAddress => ErrorCode::BlockedAddress,
            FetchError::BadScheme => ErrorCode::InvalidLink,
            FetchError::TooLarge => ErrorCode::TooLarge,
            FetchError::Timeout => ErrorCode::Timeout,
            FetchError::Status(404 | 410) => ErrorCode::NotFound,
            FetchError::Status(400..=499) => ErrorCode::Refused,
            FetchError::Status(_) | FetchError::TooManyRedirects => ErrorCode::Server,
            FetchError::Network => ErrorCode::Network,
        }
    }
}

impl From<PipelineError> for ErrorCode {
    fn from(error: PipelineError) -> Self {
        match error {
            PipelineError::Fetch(error) => error.into(),
            PipelineError::Source(_) => ErrorCode::NotAFeed,
            PipelineError::Store(error) => error.into(),
            // The page is not there, or is another one.
            PipelineError::NoLink | PipelineError::OtherSite => ErrorCode::NotFound,
            // The page has no article in it.
            PipelineError::Extract(_) => ErrorCode::Refused,
        }
    }
}

impl From<StoreError> for ErrorCode {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => ErrorCode::NotFound,
            StoreError::Database(_) | StoreError::TooNew => ErrorCode::Storage,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use feedstone_core::blocks::{BlockKind, Cell, Inline, VideoRef};
    use feedstone_core::{extract::ExtractError, sources::SourceError};
    use ts_rs::{Config, TS};

    use super::*;

    fn typescript() -> String {
        let config = Config::default();
        let types = [
            Home::decl(&config),
            Page::decl(&config),
            Card::decl(&config),
            Reason::decl(&config),
            ArticleView::decl(&config),
            FeedInfo::decl(&config),
            Settings::decl(&config),
            ErrorCode::decl(&config),
            Block::decl(&config),
            BlockKind::decl(&config),
            Cell::decl(&config),
            VideoRef::decl(&config),
            Inline::decl(&config),
        ];
        let mut file =
            "// Generated from crates/desktop/src/api.rs. Do not edit: see its test.\n\n"
                .to_owned();
        for declaration in types {
            file += &format!("export {declaration}\n\n");
        }
        let limits = [("size", SIZE), ("width", WIDTH), ("spacing", SPACING)]
            .map(|(name, (min, max))| format!("  {name}: [{min}, {max}],\n"));
        file += &format!(
            "export const readerLimits = {{\n{}}} as const;\n",
            limits.concat()
        );
        file
    }

    /// Run with `UPDATE_TYPES=1` to write the file after changing a type.
    #[test]
    fn typescript_types_are_up_to_date() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/api/types.ts");
        let expected = typescript();
        if env::var_os("UPDATE_TYPES").is_some() {
            fs::write(&path, &expected).unwrap();
        }
        let current = fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(
            current == expected,
            "ui/src/api/types.ts is out of date: run UPDATE_TYPES=1 cargo test -p feedstone-desktop"
        );
    }

    #[test]
    fn each_error_of_core_has_its_code() {
        for (error, code) in [
            (FetchError::BlockedAddress, ErrorCode::BlockedAddress),
            (FetchError::BadScheme, ErrorCode::InvalidLink),
            (FetchError::TooLarge, ErrorCode::TooLarge),
            (FetchError::TooManyRedirects, ErrorCode::Server),
            (FetchError::Timeout, ErrorCode::Timeout),
            (FetchError::Status(404), ErrorCode::NotFound),
            (FetchError::Status(410), ErrorCode::NotFound),
            (FetchError::Status(403), ErrorCode::Refused),
            (FetchError::Status(429), ErrorCode::Refused),
            (FetchError::Status(503), ErrorCode::Server),
            (FetchError::Status(302), ErrorCode::Server),
            (FetchError::Network, ErrorCode::Network),
        ] {
            assert_eq!(ErrorCode::from(error), code, "{error:?}");
        }
        assert_eq!(ErrorCode::from(StoreError::NotFound), ErrorCode::NotFound);
        assert_eq!(ErrorCode::from(StoreError::TooNew), ErrorCode::Storage);
        for (error, code) in [
            (FetchError::Timeout.into(), ErrorCode::Timeout),
            (SourceError::NotAFeed.into(), ErrorCode::NotAFeed),
            (SourceError::Malformed.into(), ErrorCode::NotAFeed),
            (StoreError::TooNew.into(), ErrorCode::Storage),
            (ExtractError::NoArticle.into(), ErrorCode::Refused),
            (PipelineError::NoLink, ErrorCode::NotFound),
            (PipelineError::OtherSite, ErrorCode::NotFound),
        ] {
            assert_eq!(ErrorCode::from(error), code);
        }
    }
}
