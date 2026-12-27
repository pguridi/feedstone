//! Turns hostile pages into blocks, plain text, metadata and tags.

pub mod choose;
pub mod convert;
pub(crate) mod date;
pub mod metadata;
mod nesting;
mod scan;
pub mod tags;

pub use dom_smoothie::dom_query::{Document, NodeId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ExtractError {
    #[error("the page has no article")]
    NoArticle,
    #[error("the page checks for bots")]
    BotCheck,
    #[error("the page is too large")]
    TooLarge,
    #[error("the page is nested too deeply, or would become so large when parsed")]
    TooDeep,
}

/// Parses a page after checking that this is safe. The only way HTML may be parsed.
pub fn parse_page(html: &str) -> Result<Document, ExtractError> {
    nesting::check(html)?;
    Ok(Document::from(html))
}
