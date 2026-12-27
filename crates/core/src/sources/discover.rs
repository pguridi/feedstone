//! Finds the feeds that a page links to.

use url::Url;

use super::web_link;
use crate::extract::parse_page;

const MAX_FEEDS: usize = 20;
/// `application/json` is not here, because sites use it for other data.
const FEED_TYPES: [&str; 4] = [
    "application/rss+xml",
    "application/atom+xml",
    "application/rdf+xml",
    "application/feed+json",
];

/// The feeds named in a page's `link` tags, in page order and without repeats. `base` is the page's
/// address.
pub fn discover(html: &str, base: &Url) -> Vec<Url> {
    let Ok(doc) = parse_page(html) else {
        return vec![];
    };
    let written_base = doc.select_single("base[href]").attr("href");
    let base = written_base
        .and_then(|link| web_link(base, &link))
        .unwrap_or_else(|| base.clone());

    let mut feeds = Vec::new();
    for link in doc.select("link[rel][type][href]").nodes() {
        let kind = link.attr_or("type", "").to_ascii_lowercase();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        let is_alternate = link
            .attr_or("rel", "")
            .split_ascii_whitespace()
            .any(|rel| rel.eq_ignore_ascii_case("alternate"));
        if !is_alternate || !FEED_TYPES.contains(&kind) {
            continue;
        }
        let feed = web_link(&base, &link.attr_or("href", ""));
        if let Some(feed) = feed.filter(|feed| !feeds.contains(feed)) {
            feeds.push(feed);
            if feeds.len() == MAX_FEEDS {
                break;
            }
        }
    }
    feeds
}
