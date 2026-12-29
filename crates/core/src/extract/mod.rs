//! Turns hostile pages into blocks, plain text, metadata and tags.

mod around;
pub mod choose;
pub mod convert;
pub(crate) mod date;
mod edges;
pub mod metadata;
mod nesting;
pub(crate) mod own_words;
mod paywall;
mod scan;
mod stream;
pub mod tags;
pub(crate) mod words;

pub use dom_smoothie::dom_query::{Document, NodeId};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ExtractError {
    #[error("the page has no article")]
    NoArticle,
    #[error("the page checks for bots")]
    BotCheck,
    #[error("the page is only for subscribers")]
    Paywalled,
    #[error("the page has too many tags or attributes")]
    TooLarge,
    #[error("the page is nested too deeply, or would become so large when parsed")]
    TooDeep,
}

/// Tags in one page, counted as `<`. Most become up to two nodes in the tree, besides those that
/// `nesting` allows the parser to add, and finding the article takes several copies of that. The
/// largest real page found has 41,000.
const MAX_TAGS: usize = 150_000;
/// Attributes in one page. Each takes a few bytes in the page and about a hundred in those copies.
/// The largest real page found has 42,000.
const MAX_ATTRIBUTES: usize = 150_000;

/// Parses a page after checking that this is safe. The only way HTML may be parsed.
///
/// When the page does not close all its `<del>`, `<s>` and `<strike>`, they become `<span>`. HTML
/// opens a forgotten one again in every later paragraph, and the tree does not show that.
pub fn parse_page(html: &str) -> Result<Document, ExtractError> {
    let attributes = nesting::check(html)?;
    if attributes > MAX_ATTRIBUTES || html.matches('<').nth(MAX_TAGS).is_some() {
        return Err(ExtractError::TooLarge);
    }
    let doc = Document::from(html);
    let deleted = doc.select(&convert::DELETED.join(", "));
    if deleted.exists() && !scan::closes_all(html, &html.to_ascii_lowercase(), &convert::DELETED) {
        deleted.rename("span");
    }
    Ok(doc)
}

/// Parses the page of an article. Parts that it sends late stand in their places, see `stream`.
pub(crate) fn parse_article(html: &str) -> Result<Document, ExtractError> {
    let page = parse_page(html)?;
    if html.contains(stream::CALL) {
        stream::put_parts_in_place(&page)?;
    }
    Ok(page)
}

/// What the relative links of a page start from. `url` is the page's address.
pub(crate) fn link_base(doc: &Document, url: &Url) -> Url {
    let written = doc.select_single("base[href]").attr("href");
    let written = written.and_then(|link| metadata::web_link(url, &link));
    written.unwrap_or_else(|| url.clone())
}
