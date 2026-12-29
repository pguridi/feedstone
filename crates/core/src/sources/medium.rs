//! People, publications and tags on Medium. Only its feeds are read, never its pages.

use url::Url;

use super::{
    FeedSource, ParsedFeed, Resolution, Source, SourceError, is_closed_page, is_under, parts,
};
use crate::fetch::Response;

/// First parts of Medium's own pages, which are no publications. For one that is missing here, the
/// feed is not found.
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
        if !is_closed_page(link) {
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
        is_under(feed, "medium.com")
    }

    fn is_shared(&self) -> bool {
        true
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let feed = FeedSource.parse(response)?;
        Ok(ParsedFeed {
            no_pages: true,
            ..feed
        })
    }
}
