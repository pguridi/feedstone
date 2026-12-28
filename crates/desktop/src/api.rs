//! The types the UI and Rust share. `ui/src/api/types.ts` is generated from them.

use feedstone_core::{
    blocks::Block,
    extract::ExtractError,
    home::InvalidCursor,
    pipeline::PipelineError,
    store::{FeedError, StoreError},
};
use serde::Serialize;
#[cfg(test)]
use ts_rs::TS;

use crate::channel::Channel;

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
    pub page_error: Option<PageError>,
    /// Whether `page_error` leaves out only pictures: the feed has the whole text.
    pub only_pictures: bool,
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
    /// The data was used by a newer version of the app, so this one leaves it alone.
    TooNew,
    /// Anything else, such as a call that Tauri itself refuses.
    Unknown,
}

/// This app, and the update that waits for a restart.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct UpdateInfo {
    pub version: String,
    #[cfg_attr(test, ts(inline))]
    pub channel: Channel,
    /// The version that a restart brings. `null` when there is none.
    pub ready: Option<String>,
}

/// Why there is no update, or why it was not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum UpdateError {
    /// The server could not be reached.
    Offline,
    /// The server has no usable answer, or this app takes no updates.
    Unavailable,
    /// The update is not one that this app may install.
    Refused,
    /// It is good, but the app could not be replaced.
    NotInstalled,
}

/// Why the page of an article could not be loaded: an error like any other, or what is there instead
/// of the article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(untagged)]
pub enum PageError {
    Error(ErrorCode),
    Instead(#[cfg_attr(test, ts(inline))] Instead),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Instead {
    /// The home page of the site.
    HomePage,
    /// Another page, such as one to sign in.
    OtherPage,
    /// A file, such as a PDF.
    #[serde(rename = "not_a_page")]
    File,
}

impl From<PipelineError> for PageError {
    fn from(error: PipelineError) -> Self {
        match error {
            PipelineError::HomePage => PageError::Instead(Instead::HomePage),
            PipelineError::OtherPage => PageError::Instead(Instead::OtherPage),
            PipelineError::NotAPage => PageError::Instead(Instead::File),
            PipelineError::NoLink | PipelineError::OtherSite => {
                PageError::Error(ErrorCode::NotFound)
            }
            PipelineError::Extract(ExtractError::TooLarge | ExtractError::TooDeep) => {
                PageError::Error(ErrorCode::TooLarge)
            }
            // The page has no article in it.
            PipelineError::Extract(_) => PageError::Error(ErrorCode::Refused),
            error => PageError::Error(error.into()),
        }
    }
}

impl From<FeedError> for ErrorCode {
    fn from(error: FeedError) -> Self {
        match error {
            FeedError::NotAFeed => ErrorCode::NotAFeed,
            FeedError::InvalidLink => ErrorCode::InvalidLink,
            FeedError::BlockedAddress => ErrorCode::BlockedAddress,
            FeedError::NotFound => ErrorCode::NotFound,
            FeedError::Network => ErrorCode::Network,
            FeedError::Timeout => ErrorCode::Timeout,
            FeedError::TooLarge => ErrorCode::TooLarge,
            FeedError::Refused => ErrorCode::Refused,
            FeedError::Server => ErrorCode::Server,
            FeedError::Storage => ErrorCode::Storage,
            FeedError::Unknown => ErrorCode::Unknown,
        }
    }
}

impl From<PipelineError> for ErrorCode {
    fn from(error: PipelineError) -> Self {
        match error {
            PipelineError::Store(error) => error.into(),
            error => FeedError::from(&error).into(),
        }
    }
}

/// A place in a list that the UI made up names nothing.
impl From<InvalidCursor> for ErrorCode {
    fn from(_: InvalidCursor) -> Self {
        ErrorCode::NotFound
    }
}

impl From<StoreError> for ErrorCode {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => ErrorCode::NotFound,
            StoreError::Database(_) => ErrorCode::Storage,
            StoreError::TooNew => ErrorCode::TooNew,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use feedstone_core::{
        blocks::{BlockKind, Cell, Inline, VideoRef},
        fetch::FetchError,
        settings::{SIZE, SPACING, Settings, WIDTH},
        sources::SourceError,
    };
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
            UpdateInfo::decl(&config),
            UpdateError::decl(&config),
            PageError::decl(&config),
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
            assert_eq!(
                ErrorCode::from(PipelineError::from(error)),
                code,
                "{error:?}"
            );
        }
        for (error, code) in [
            (
                PipelineError::from(SourceError::NotAFeed),
                ErrorCode::NotAFeed,
            ),
            (SourceError::Malformed.into(), ErrorCode::NotAFeed),
            (StoreError::NotFound.into(), ErrorCode::NotFound),
            (StoreError::TooNew.into(), ErrorCode::TooNew),
        ] {
            let name = format!("{error:?}");
            assert_eq!(ErrorCode::from(error), code, "{name}");
        }
    }

    #[test]
    fn each_error_of_a_page_has_its_code() {
        for (error, code) in [
            (PipelineError::NoLink, "not_found"),
            (PipelineError::OtherSite, "not_found"),
            (ExtractError::NoArticle.into(), "refused"),
            (ExtractError::TooLarge.into(), "too_large"),
            (FetchError::Timeout.into(), "timeout"),
            (PipelineError::HomePage, "home_page"),
            (PipelineError::OtherPage, "other_page"),
            (PipelineError::NotAPage, "not_a_page"),
        ] {
            let name = format!("{error:?}");
            assert_eq!(serde_json::json!(PageError::from(error)), code, "{name}");
        }
    }
}
