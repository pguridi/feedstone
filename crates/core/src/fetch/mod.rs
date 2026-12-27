//! Fetches outside content under size, time, redirect and address limits.

use std::time::Duration;

use url::Url;

mod address;
mod client;

pub use address::is_public;
pub use client::Fetcher;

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
    /// From `get`, text that is always UTF-8, even when the text still declares another encoding. Empty unless the status
    /// is 2xx, so an error page or bot check is never taken for content.
    ///
    /// It can be up to three times `max_bytes` long, because the limit is applied before
    /// conversion and one byte of an older encoding can take three in UTF-8.
    /// From `get_bytes`, the bytes as they arrived, also empty unless the status is 2xx.
    pub body: Body,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// How long the server asks us to wait. The server chooses it, so it can be very long.
    pub retry_after: Option<Duration>,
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
