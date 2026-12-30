//! Fetches outside content under size, time, redirect and address limits.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use url::Url;

mod address;
mod client;
mod key;
mod server;

pub use address::{AddressError, Reach, is_public, server_address};
pub(crate) use address::{is_private_ip, is_upgrade, with_ending};
pub use client::Fetcher;
pub(crate) use client::decode;
pub use key::{KeyAnswer, KeyError, KeyFetcher, Limits, SetupError};
pub use server::{Account, ServerError, ServerFetcher};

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
    /// Gets every byte of the body that arrives, after decompression. So the number is there also after
    /// an error, and a size that a server only announces adds nothing.
    pub read: Option<Arc<AtomicU64>>,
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

/// A part of a file to fetch. It has no `Debug`, because the address may hold a secret.
#[derive(Clone)]
pub struct PartRequest {
    pub url: Url,
    /// The first byte.
    pub start: u64,
    /// How many bytes, or fewer where the file ends.
    pub len: usize,
    /// The `etag` of the file that the part must belong to. If the server has another file by now, it
    /// sends that one whole, with status 200. A weak one is not sent, because it cannot be used here.
    pub if_range: Option<String>,
}

/// What a server answered. `bytes` is exactly the part that was asked for if the status is 206 and
/// there is no `fault`. It has no `Debug`, for the same reason as `PartRequest`.
#[derive(Clone)]
pub struct PartResponse {
    /// The address after redirects, to ask for the next part. It may contain a password.
    pub final_url: Url,
    pub status: u16,
    /// How long the whole file is. `None` unless the status is 206.
    pub total: Option<u64>,
    pub etag: Option<String>,
    /// Empty unless the status is 206.
    pub bytes: Vec<u8>,
    /// Why `bytes` is not the part. What did arrive is there, so that it can be counted.
    pub fault: Option<PartFault>,
    /// As in `Response`.
    pub retry_after: Option<Duration>,
}

/// Why a part did not arrive as it was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartFault {
    /// The server says that it is another part, or sends more than it says.
    Unfit,
    /// It ended too early.
    Broken(FetchError),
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
    /// success with this error. From `KeyFetcher`, one that is neither a success nor an error.
    #[error("unusable response with status {0}")]
    Status(u16),
    /// The connection failed, or the response could not be decompressed.
    #[error("network failure")]
    Network,
}
