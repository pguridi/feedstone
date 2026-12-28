//! Podcasts, from their page on Apple Podcasts or by name.
//!
//! Apple only tells where the feed of a show is. The feed is on the show's own host, and
//! `FeedSource` reads it.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use url::Url;

use super::{Resolution, Source, SourceError};
use crate::fetch::{Request, Response};
use crate::opml::{clean_name, web_address};

const MAX_BYTES: usize = 1_000_000;
/// Longest text to search for, in characters.
const MAX_TEXT: usize = 100;
/// How many podcasts a search asks for and reads.
const MAX_FOUND: usize = 25;

pub struct ApplePodcasts;

impl Source for ApplePodcasts {
    fn id(&self) -> &'static str {
        "podcasts"
    }

    /// Apple allows about 20 calls a minute.
    fn gap(&self) -> Duration {
        Duration::from_secs(3)
    }

    /// The page of a show, such as `/us/podcast/the-daily/id1200361736`.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let is_apple = matches!(
            link.host_str(),
            Some("podcasts.apple.com" | "itunes.apple.com")
        );
        if !is_apple {
            return None;
        }
        let path: Vec<_> = link
            .path_segments()?
            .filter(|part| !part.is_empty())
            .collect();
        // The country and the name of the show may be missing.
        let id = match path[..] {
            ["podcast", id] | ["podcast", _, id] => id,
            [country, "podcast", id] | [country, "podcast", _, id] if country.len() == 2 => id,
            _ => return None,
        };
        let id: u64 = id.strip_prefix("id")?.parse().ok()?;
        let id = id.to_string();
        let lookup = request("lookup", &[("id", &id), ("entity", "podcast")]);
        lookup.map(Resolution::Ask)
    }

    fn read_answer(&self, _link: &Url, answer: &Response) -> Result<Url, SourceError> {
        let shows = results(answer)?;
        let feed = shows.iter().find_map(feed_of);
        feed.ok_or(SourceError::NotAFeed)
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}

/// A podcast from Apple's search. Its names are plain text of at most 500 characters.
///
/// It has no `Debug`, because an address may be a secret.
#[derive(Clone)]
pub struct FoundPodcast {
    /// The host of the feed when the podcast has no name.
    pub title: String,
    /// Empty when it is not known.
    pub author: String,
    pub feed: Url,
}

/// Asks Apple for podcasts by name. `None` for empty text. `country` is a code of two letters, and
/// `US` stands for anything else.
pub fn search_request(text: &str, country: &str) -> Option<Request> {
    let text: String = text.trim().chars().take(MAX_TEXT).collect();
    if text.is_empty() {
        return None;
    }
    let is_code = country.len() == 2 && country.bytes().all(|c| c.is_ascii_alphabetic());
    let country = if is_code { country } else { "US" };
    request(
        "search",
        &[
            ("media", "podcast"),
            ("entity", "podcast"),
            ("limit", &MAX_FOUND.to_string()),
            ("country", &country.to_ascii_uppercase()),
            ("term", &text),
        ],
    )
}

/// Reads the answer to [`search_request`]. Podcasts without a feed that can be fetched are left out.
pub fn read_results(answer: &Response) -> Result<Vec<FoundPodcast>, SourceError> {
    let read = |show: &Value| {
        let feed = feed_of(show)?;
        let name = |field: &str| clean_name(show[field].as_str().unwrap_or_default().trim());
        let title = match name("collectionName") {
            title if title.is_empty() => feed.host_str()?.to_string(),
            title => title,
        };
        Some(FoundPodcast {
            title,
            author: name("artistName"),
            feed,
        })
    };
    Ok(results(answer)?.iter().filter_map(read).collect())
}

fn request(path: &str, parameters: &[(&str, &str)]) -> Option<Request> {
    let mut url = Url::parse("https://itunes.apple.com/").ok()?;
    url.set_path(path);
    url.query_pairs_mut().extend_pairs(parameters);
    Some(Request {
        url,
        max_bytes: MAX_BYTES,
        etag: None,
        last_modified: None,
        read: None,
    })
}

/// Each show is read by itself, so that a damaged one does not hide the others.
#[derive(Deserialize)]
struct Answer<'a> {
    #[serde(borrow)]
    results: Vec<&'a RawValue>,
}

fn results(answer: &Response) -> Result<Vec<Value>, SourceError> {
    // The body of an error is empty, so it is malformed too.
    let answer: Answer = serde_json::from_str(&answer.body).map_err(|_| SourceError::Malformed)?;
    let shows = answer.results.into_iter().take(MAX_FOUND);
    Ok(shows
        .filter_map(|show| serde_json::from_str(show.get()).ok())
        .collect())
}

fn feed_of(show: &Value) -> Option<Url> {
    let feed = web_address(show["feedUrl"].as_str()?)?;
    // A public list has no reason to give one with a login.
    (feed.username().is_empty() && feed.password().is_none()).then_some(feed)
}
