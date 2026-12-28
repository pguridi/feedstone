//! Finds the feeds of a page.

use dom_smoothie::dom_query::NodeRef;
use url::Url;

use crate::extract::metadata::web_link;
use crate::extract::{link_base, parse_page};

const MAX_DECLARED: usize = 20;
/// Few, because a list of posts may have `feed` in each link and leave no try for common addresses.
const MAX_LINKS: usize = 2;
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
/// the page declares, then up to two of its links that look like feeds, then common addresses on
/// the same site. Only the first are certain to be meant as feeds, so try a few and stop at one that
/// works. `base` is the page's address.
pub fn discover(html: &str, base: &Url) -> Vec<Url> {
    find_feeds(html, base).all
}

/// Only those that the page declares. The first one is what the user gets for the address of the page.
pub fn declared(html: &str, base: &Url) -> Vec<Url> {
    let mut found = find_feeds(html, base);
    found.all.truncate(found.declared);
    found.all
}

/// What `discover` gives, and where it is from.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub all: Vec<Url>,
    /// How many of the first ones the page declares.
    pub declared: usize,
    /// How many of the first ones the page names at all. The rest are guesses.
    pub named: usize,
}

pub(crate) fn find_feeds(html: &str, base: &Url) -> Found {
    let mut feeds = Vec::new();
    let mut declared = 0;
    if let Ok(doc) = parse_page(html) {
        let link_base = link_base(&doc, base);
        let mut add = |selector: &str, is_feed: fn(&NodeRef) -> bool, max: usize| {
            let limit = feeds.len() + max;
            let links = doc.select(selector);
            for link in links.nodes().iter().filter(|link| is_feed(link)) {
                let feed = web_link(&link_base, &link.attr_or("href", ""));
                feeds.extend(feed.filter(|feed| !feeds.contains(feed)));
                if feeds.len() == limit {
                    break;
                }
            }
            feeds.len()
        };
        declared = add(
            "link[rel~=alternate][type][href]",
            is_declared,
            MAX_DECLARED,
        );
        add("a[href]", looks_like_feed, MAX_LINKS);
    }
    let named = feeds.len();
    for path in COMMON {
        let feed = web_link(base, path);
        feeds.extend(feed.filter(|feed| !feeds.contains(feed)));
    }
    Found {
        all: feeds,
        declared,
        named,
    }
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
