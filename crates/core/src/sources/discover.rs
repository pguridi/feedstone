//! Finds the feeds of a page.

use dom_smoothie::dom_query::NodeRef;
use url::Url;

use crate::extract::metadata::web_link;
use crate::extract::parse_page;

const MAX_FEEDS: usize = 20;
/// `application/json` is not here, because sites use it for other data.
const FEED_TYPES: [&str; 6] = [
    "application/rss+xml",
    "application/atom+xml",
    "application/rdf+xml",
    "application/feed+json",
    "application/xml",
    "text/xml",
];
/// Where many sites have their feed.
const COMMON: [&str; 5] = ["/feed", "/rss", "/index.xml", "/feed.xml", "/atom.xml"];

/// Addresses that may be a feed of this page, the most likely first and without repeats: those that
/// the page declares, then its links that look like feeds, then common addresses on the same site.
/// Only the first are certain to be meant as feeds, so try a few and stop at one that works. `base`
/// is the page's address.
pub fn discover(html: &str, base: &Url) -> Vec<Url> {
    find_feeds(html, base).0
}

/// The same as `discover`, with how many of the first ones the page declares.
pub(crate) fn find_feeds(html: &str, base: &Url) -> (Vec<Url>, usize) {
    let mut feeds = Vec::new();
    let mut declared_feeds = 0;
    if let Ok(doc) = parse_page(html) {
        let written_base = doc.select_single("base[href]").attr("href");
        let link_base = written_base
            .and_then(|link| web_link(base, &link))
            .unwrap_or_else(|| base.clone());
        let declared = doc.select("link[rel~=alternate][type][href]");
        let declared = declared.nodes().iter().filter(|link| is_declared(link));
        let links = doc.select("a[href]");
        let links = links.nodes().iter().filter(|link| looks_like_feed(link));
        let declared = declared.map(|link| (link, true));
        for (link, is_declared) in declared.chain(links.map(|link| (link, false))) {
            let feed = web_link(&link_base, &link.attr_or("href", ""));
            if let Some(feed) = feed.filter(|feed| !feeds.contains(feed)) {
                feeds.push(feed);
                declared_feeds += usize::from(is_declared);
                if feeds.len() == MAX_FEEDS {
                    break;
                }
            }
        }
    }
    for path in COMMON {
        let feed = web_link(base, path);
        feeds.extend(feed.filter(|feed| !feeds.contains(feed)));
    }
    (feeds, declared_feeds)
}

fn is_declared(link: &NodeRef) -> bool {
    let kind = link.attr_or("type", "").to_ascii_lowercase();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    FEED_TYPES.contains(&kind)
}

/// Whether a link has a word for feeds in its address or in what describes it.
fn looks_like_feed(link: &NodeRef) -> bool {
    let has_word = |text: &str| {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                ["rss", "feed", "feeds", "atom"]
                    .iter()
                    .any(|name| word.eq_ignore_ascii_case(name))
            })
    };
    let address = link.attr_or("href", "");
    // A fragment is a place in a page.
    let address = address.split('#').next().unwrap_or_default();
    !address.is_empty()
        && (has_word(address)
            || ["rel", "class", "title"]
                .iter()
                .any(|name| has_word(&link.attr_or(name, ""))))
}
