//! Fetches outside content under size, time, redirect and address limits.

use std::time::Duration;

use url::Url;

mod address;
mod client;

pub(crate) use address::is_private_ip;
pub use address::is_public;
pub use client::Fetcher;
pub(crate) use client::decode;

/// Whether a link leads to a web page or file, the only kind that is fetched.
pub fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// What to fetch. It has no `Debug`, because the link of a private feed is a secret.
#[derive(Clone)]
pub struct Request {
    pub url: Url,
    /// The most bytes to accept, counted after decompression.
    pub max_bytes: usize,
    /// The `etag` of the last response, to get a 304 if nothing changed.
    pub etag: Option<String>,
    /// The `last_modified` of the last response, for the same purpose.
    pub last_modified: Option<String>,
}

/// What a server answered, whatever the status: check `status` before using the rest. It has no
/// `Debug`, for the same reason as `Request`.
#[derive(Clone)]
pub struct Response<Body = String> {
    /// The address after redirects, without the user name and password a link may contain.
    pub final_url: Url,
    pub status: u16,
    /// Empty unless the status is 2xx, so an error page or bot check is never taken for content.
    pub body: Body,
    /// What the server says it is, which may be wrong.
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// How long the server asks us to wait. The server chooses it, so it can be very long.
    pub retry_after: Option<Duration>,
}

/// How many characters of a page without a type are searched for signs of a file.
const FILE_SEARCH: usize = 1_500;

impl Response {
    /// Whether the server says that this is a web page or, when it says nothing, whether it could be.
    pub(crate) fn is_html(&self) -> bool {
        // Some servers send every file as HTML.
        if self.body.trim_start().starts_with("%PDF-") {
            return false;
        }
        let declared = self.content_type.as_deref().unwrap_or_default();
        let kind = declared.split([';', ',']).next().unwrap_or_default().trim();
        if !kind.is_empty() {
            return ["text/html", "application/xhtml+xml"]
                .iter()
                .any(|html| kind.eq_ignore_ascii_case(html));
        }
        // Only files have control characters other than spaces, line ends and escapes.
        let is_binary =
            |c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{e}'..='\u{1a}' | '\u{1c}'..='\u{1f}');
        let mut start = self.body.chars().take(FILE_SEARCH);
        !start.any(is_binary)
    }
}

/// Why there is no response. The messages are for developers and never contain the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    #[error("address is not public")]
    BlockedAddress,
    #[error("not an http or https link")]
    BadScheme,
    #[error("response is too large")]
    TooLarge,
    #[error("too many redirects")]
    TooManyRedirects,
    #[error("timed out")]
    Timeout,
    /// From `Fetcher`, a redirect without a usable destination. Other statuses arrive in
    /// `Response`, which also carries `retry_after`, and `pipeline` reports those that are not a
    /// success with this error.
    #[error("unusable response with status {0}")]
    Status(u16),
    /// The connection failed, or the response could not be decompressed.
    #[error("network failure")]
    Network,
}
