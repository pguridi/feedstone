//! The source contract and the built-in sources.
//!
//! A source says what to fetch and reads the response. It gets no fetcher, store or key, so plugins
//! can use the same contract later.

use url::Url;

use crate::blocks::Block;
use crate::extract::metadata::Metadata;
use crate::fetch::{Request, Response};

pub mod discover;
pub mod feed;
mod trim;

pub use discover::discover;
pub use feed::FeedSource;

/// Version of [`Source`] and its types. Raise it when a source written for the old one would break.
pub const CONTRACT_VERSION: u32 = 1;

pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    /// Whether this source can read what is behind a link.
    fn recognises(&self, link: &Url) -> bool;
    /// What core must fetch.
    fn plan(&self, link: &Url) -> Vec<Request>;
    /// Reads one response. Check its status first: the body of an error is empty.
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError>;
}

/// What a source read. All of it is outside content.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFeed {
    /// Plain text. Empty when the feed has no title.
    pub title: String,
    pub site: Option<Url>,
    pub items: Vec<ParsedItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedItem {
    /// Tells the item from others in the same feed, and stays the same between fetches.
    pub key: String,
    pub link: Option<Url>,
    pub metadata: Metadata,
    /// As the feed wrote them. Use `clean_tags` before storing or showing them.
    pub raw_tags: Vec<String>,
    pub blocks: Vec<Block>,
    /// Whether the feed probably has only part of the article.
    pub is_excerpt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("not a feed")]
    NotAFeed,
    #[error("the feed is broken or not safe to read")]
    Malformed,
}

/// Longest link kept, in bytes.
const MAX_LINK: usize = 2_048;

/// An absolute http or https link.
fn web_link(base: &Url, link: &str) -> Option<Url> {
    let link = link.trim();
    if link.is_empty() || link.len() > MAX_LINK {
        return None;
    }
    base.join(link).ok().filter(is_web)
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}
