//! Publications on Substack. Its terms allow reading the feed, but not the pages.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError, may_be_feed, parts};
use crate::fetch::Response;

/// Names under `substack.com` that are no publications.
const PAGES: [&str; 4] = ["api", "open", "support", "www"];

pub struct Substack;

impl Source for Substack {
    fn id(&self) -> &'static str {
        "substack"
    }

    /// The feed of a publication, from any of its pages. A person's profile does not tell what they
    /// publish.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let parts = parts(link);
        let name = match (link.host_str()?.strip_suffix(".substack.com")?, &parts[..]) {
            // What the app shares. The name can have any case here.
            ("open", ["pub", name, ..]) => *name,
            (_, ["feed", ..]) => return None,
            (name, _) => name,
        }
        .to_ascii_lowercase();
        // It becomes part of a host, so it must be one plain label.
        let is_allowed = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let is_label = !name.is_empty() && name.chars().all(is_allowed);
        if !is_label || PAGES.contains(&name.as_str()) || may_be_feed(link, &parts) {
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
