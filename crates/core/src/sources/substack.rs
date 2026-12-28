//! Publications on Substack. Its terms allow reading the feed, but not the pages.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError};
use crate::fetch::Response;

/// Names under `substack.com` that are no publications.
const PAGES: [&str; 3] = ["api", "open", "www"];

pub struct Substack;

impl Source for Substack {
    fn id(&self) -> &'static str {
        "substack"
    }

    /// The feed of a publication, from any of its pages. A person's profile does not tell what they
    /// publish.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let name = link.host_str()?.strip_suffix(".substack.com")?;
        let is_feed = link.path_segments()?.next() == Some("feed");
        if is_feed || name.contains('.') || PAGES.contains(&name) {
            return None;
        }
        let feed = format!("https://{name}.substack.com/feed");
        Url::parse(&feed).ok().map(Resolution::Feed)
    }

    /// All feeds there, also those of podcasts, because the terms hold for them too.
    fn reads(&self, feed: &Url) -> bool {
        let host = feed.host_str().unwrap_or_default();
        host == "substack.com" || host.ends_with(".substack.com")
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let feed = FeedSource.parse(response)?;
        Ok(ParsedFeed {
            no_pages: true,
            ..feed
        })
    }
}
