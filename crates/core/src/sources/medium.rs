//! People, publications and tags on Medium. Only its feeds are read, never its pages.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError, may_be_feed, parts};
use crate::fetch::Response;

/// First parts of Medium's own pages, which are no publications. For one that is missing here, the
/// feed is not found, and the link is tried as an ordinary one.
const PAGES: [&str; 11] = [
    "about",
    "m",
    "me",
    "membership",
    "new-story",
    "p",
    "plans",
    "search",
    "tag",
    "tags",
    "u",
];

/// Hosts under `medium.com` that are no publications.
const HOSTS: [&str; 2] = ["help.medium.com", "link.medium.com"];

pub struct Medium;

impl Source for Medium {
    fn id(&self) -> &'static str {
        "medium"
    }

    /// The feed of a person, a publication or a tag, from any of their pages.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let host = link.host_str()?;
        let parts = parts(link);
        // `/feed/@name` and `/@name/feed` are both feeds.
        if parts.first() == Some(&"feed")
            || parts.last() == Some(&"feed")
            || may_be_feed(link, &parts)
        {
            return None;
        }
        let feed = if matches!(host, "medium.com" | "www.medium.com") {
            match parts[..] {
                ["tag", tag, ..] => format!("https://medium.com/feed/tag/{tag}"),
                [name, ..] if !PAGES.contains(&name) => format!("https://medium.com/feed/{name}"),
                _ => return None,
            }
        } else if host.ends_with(".medium.com") && !HOSTS.contains(&host) {
            format!("https://{host}/feed")
        } else {
            return None;
        };
        Url::parse(&feed).ok().map(Resolution::Feed)
    }

    fn reads(&self, feed: &Url) -> bool {
        let host = feed.host_str().unwrap_or_default();
        host == "medium.com" || host.ends_with(".medium.com")
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let feed = FeedSource.parse(response)?;
        Ok(ParsedFeed {
            no_pages: true,
            ..feed
        })
    }
}
