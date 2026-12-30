//! The source contract and the built-in sources.
//!
//! A source says what to fetch and reads the response. It gets no fetcher, store or key, so plugins
//! can use the same contract later.

use std::fmt;
use std::time::Duration;

use url::Url;

use crate::blocks::Block;
use crate::extract::metadata::{Metadata, host_of, without_login};
use crate::fetch::{Request, Response, is_web};
use crate::store::is_spelling_of;

pub mod arxiv;
pub mod bluesky;
pub mod discover;
mod ending;
mod excerpt;
pub mod feed;
pub mod github;
pub mod hacker_news;
mod json;
pub mod mastodon;
pub mod medium;
pub mod podcasts;
mod private;
pub mod substack;
mod trim;

pub use private::may_be_private;

pub use arxiv::Arxiv;
pub use bluesky::Bluesky;
pub use discover::{declared, discover};
pub use feed::FeedSource;
pub use github::GitHub;
pub use hacker_news::HackerNews;
pub use mastodon::Mastodon;
pub use medium::Medium;
pub use podcasts::ApplePodcasts;
pub use substack::Substack;

/// Version of [`Source`] and its types. Raise it when a source written for the old one would break.
pub const CONTRACT_VERSION: u32 = 3;

/// Where the feed behind a link is. It has no `Debug`, because the address may be a secret.
pub enum Resolution {
    Feed(Url),
    /// The feed's address is in the answer to this request. See [`Source::read_answer`].
    Ask(Request),
}

/// Most sources are feeds at an address that is made from a link. They need only the first three
/// methods.
pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    /// The feed behind a link. `None` when the link is of no use to this source, and also for an
    /// address that is a feed already: it is never changed.
    fn resolve(&self, link: &Url) -> Option<Resolution>;
    /// Whether this source reads the feed at this address. Worked out from the address each time.
    fn reads(&self, feed: &Url) -> bool;
    /// Reads the address of the feed from the answer to [`Resolution::Ask`]. Check its status first:
    /// the body of an error is empty.
    fn read_answer(&self, _link: &Url, _answer: &Response) -> Result<Url, SourceError> {
        Err(SourceError::NotAFeed)
    }
    /// What core must fetch.
    fn plan(&self, feed: &Url) -> Request {
        FeedSource.plan(feed)
    }
    /// Reads what [`Source::plan`] asked for. Core has checked the status.
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        FeedSource.parse(response)
    }
    /// What else to fetch for a feed. Core makes only the first of these requests: no source needs
    /// another.
    fn more(&self, _feed: &ParsedFeed) -> Vec<Request> {
        vec![]
    }
    /// Adds what the answers to [`Source::more`] say. Some may be missing, and any may be an error.
    fn parse_more(&self, _feed: &mut ParsedFeed, _answers: &[Response]) {}
    /// The least time between two requests of this source, which then uses one connection.
    fn gap(&self) -> Duration {
        Duration::ZERO
    }
    /// Whether many people share its hosts, so that the icon of the site is not theirs.
    fn is_shared(&self) -> bool {
        false
    }
}

/// In the order in which they are asked. [`FeedSource`] is last and reads everything.
pub struct Sources(Vec<Box<dyn Source>>);

impl Sources {
    pub fn built_in() -> Sources {
        Sources::new(vec![
            Box::new(Bluesky),
            Box::new(GitHub),
            Box::new(Substack),
            Box::new(Medium),
            Box::new(Arxiv),
            Box::new(HackerNews),
            Box::new(ApplePodcasts),
            // A profile can be on any host, so the sources that know theirs come first.
            Box::new(Mastodon),
        ])
    }

    /// Adds `FeedSource` to these.
    pub fn new(mut sources: Vec<Box<dyn Source>>) -> Sources {
        sources.push(Box::new(FeedSource));
        Sources(sources)
    }

    /// The first source that knows a link. An ordinary link is `FeedSource`'s, and stays as it is:
    /// it may be a feed, or a page that names one. `None` for a link that is not of the web.
    pub fn resolve(&self, link: &Url) -> Option<(&dyn Source, Resolution)> {
        if !is_web(link) {
            return None;
        }
        self.all()
            .find_map(|source| Some((source, source.resolve(link)?)))
    }

    /// The source that reads the feed at an address.
    pub fn of(&self, feed: &Url) -> &dyn Source {
        self.all()
            .find(|source| source.reads(feed))
            .unwrap_or(&FeedSource)
    }

    fn all(&self) -> impl Iterator<Item = &dyn Source> {
        self.0.iter().map(Box::as_ref)
    }
}

/// The parts of a path that are not empty.
fn parts(link: &Url) -> Vec<&str> {
    let parts = link.path_segments().into_iter().flatten();
    parts.filter(|part| !part.is_empty()).collect()
}

/// Whether a part of a path is a plain name, which can stand in another address.
fn is_name(part: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    part.chars().all(is_allowed) && part.contains(|c| c != '.')
}

/// Whether a link may be a feed already, by the ending of the last of these parts of its path or by
/// what its query asks for. A source leaves such a link as it is.
fn may_be_feed(link: &Url, parts: &[&str]) -> bool {
    ends_like_feed(parts)
        || link
            .query_pairs()
            .any(|(name, _)| matches!(&*name, "feed" | "format"))
}

fn ends_like_feed(parts: &[&str]) -> bool {
    let ending = parts.last().and_then(|part| part.rsplit_once('.'));
    let ending = ending.map(|(_, ending)| ending.to_ascii_lowercase());
    matches!(ending.as_deref(), Some("atom" | "json" | "rss" | "xml"))
}

/// Whether an address is on this site or on a name below it.
fn is_under(url: &Url, site: &str) -> bool {
    let name = host_of(url).strip_suffix(site);
    name.is_some_and(|name| name.is_empty() || name.ends_with('.'))
}

/// Whether an address is on Substack or Medium, which allow reading their feeds but not their pages.
/// Publications there that have a domain of their own are not known by it.
pub(crate) fn allows_only_feeds(url: &Url) -> bool {
    Substack.reads(url) || Medium.reads(url)
}

/// Whether a link leads to a page there, and not to a feed. Only its path tells: a query can stand
/// behind any page.
pub(crate) fn is_closed_page(link: &Url) -> bool {
    let parts = parts(link);
    // `/feed/@name` and `/@name/feed` are both feeds of Medium.
    allows_only_feeds(link)
        && ![parts.first(), parts.last()].contains(&Some(&"feed"))
        && !ends_like_feed(&parts)
}

/// Whether what answered from this site was written by a service for others, and may speak for the page
/// with this `page_key`. Whoever publishes on Substack or Medium chooses neither where the links of the
/// feed lead nor what it says about its pages. On arXiv they can upload any file, so it speaks only
/// for its own.
pub(crate) fn is_service(origin: &Url, page_key: &str) -> bool {
    allows_only_feeds(origin) || (Arxiv.reads(origin) && arxiv::has_page(page_key))
}

/// A word that ends in one of these names a secret, such as `apikey`.
const SECRET_ENDS: [&str; 4] = ["key", "password", "secret", "token"];
/// These do so only as a whole word: many others end in them.
const SECRETS: [&str; 3] = ["auth", "sig", "signature"];
/// From this length on, a part of a path that mixes letters and digits is a token.
const TOKEN: usize = 20;

/// Whether an address probably holds a secret. It can miss some. This decides what the app shows and exports; what goes
/// to an AI is decided by `may_be_private`.
pub fn looks_private(url: &Url) -> bool {
    let is_secret = |name: &str| {
        let name = name.to_ascii_lowercase();
        let mut words = name.split(|c: char| !c.is_ascii_alphanumeric());
        words.any(|word| {
            SECRETS.contains(&word) || SECRET_ENDS.iter().any(|end| word.ends_with(end))
        })
    };
    // The titles in addresses have hyphens between their words.
    let is_token = |part: &str| {
        part.len() >= TOKEN
            && !part.contains('-')
            && part.contains(|c: char| c.is_ascii_alphabetic())
            && part.contains(|c: char| c.is_ascii_digit())
    };
    let channel = youtube_channel(url);
    let is_token = |part: &str| is_token(part) && Some(part) != channel;
    let mut parts = url.path_segments().into_iter().flatten();
    !url.username().is_empty()
        || url.password().is_some()
        || url
            .query_pairs()
            .any(|(name, value)| !value.is_empty() && is_secret(&name))
        || parts.any(|part| part.eq_ignore_ascii_case("private") || is_token(part))
}

fn is_youtube(url: &Url) -> bool {
    matches!(url.host_str(), Some("youtube.com" | "www.youtube.com"))
}

/// The ID in the address of a channel, which anybody may see though it looks like a token.
fn youtube_channel(url: &Url) -> Option<&str> {
    let mut parts = url.path_segments()?;
    let id = parts
        .next()
        .filter(|part| *part == "channel" && is_youtube(url));
    let id = id.and_then(|_| parts.next())?;
    (id.len() == 24 && id.starts_with("UC")).then_some(id)
}

/// What a source read. All of it is outside content.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFeed {
    /// Plain text. Empty when the feed has no title.
    pub title: String,
    pub site: Option<Url>,
    /// The picture that the feed gives of itself. It may hold a token, and be anything.
    pub picture: Option<Url>,
    /// Whether the pages of its articles must not be fetched.
    pub no_pages: bool,
    pub items: Vec<ParsedItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedItem {
    /// Tells the item from others in the same feed, and stays the same between fetches.
    pub key: String,
    pub link: Option<Url>,
    pub metadata: Metadata,
    /// As the feed wrote them. Use `clean_tags` before storing or showing them.
    pub raw_tags: Vec<String>,
    pub blocks: Vec<Block>,
    /// Whether the feed probably has only part of the article.
    pub is_excerpt: bool,
    /// Whether the feed says that it left out pictures of the article.
    pub lacks_pictures: bool,
    /// Where people talk about it.
    pub discussion: Option<Url>,
    /// What readers gave it there. `None` when it is not known.
    pub points: Option<u32>,
    /// The episode, when it is one of a podcast.
    pub audio: Option<Audio>,
}

/// The sound of an episode.
#[derive(Clone, PartialEq, Eq)]
pub struct Audio {
    /// It may hold a secret, such as the token of somebody who pays for a podcast.
    pub url: Url,
    /// How long the feed says that it is.
    pub seconds: Option<u32>,
}

/// The longest address of an episode, in bytes.
const MAX_AUDIO: usize = 8_192;

impl Audio {
    /// As it may be stored: at an address of the web that is not too long, and without a login.
    pub(crate) fn checked(self) -> Option<Audio> {
        let url = without_login(self.url);
        let is_kept = is_web(&url) && url.as_str().len() <= MAX_AUDIO;
        is_kept.then_some(Audio { url, ..self })
    }

    /// Whether a link is only the address of the episode, in any spelling.
    pub fn is_at(&self, link: &Url) -> bool {
        is_spelling_of(link, &self.url)
    }
}

/// Without the address: see `url`.
impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Audio")
            .field("seconds", &self.seconds)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("not a feed")]
    NotAFeed,
    #[error("the feed is broken or not safe to read")]
    Malformed,
}
