//! The catalogue: feeds by topic, for browsing and for suggestions. `docs/catalogue.md` says how it
//! is made, and `examples/catalogue.rs` checks that its feeds still answer.

use std::collections::HashMap;
use std::sync::LazyLock;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::extract::metadata::{owner_key, page_key};
use crate::settings::ReadingLanguage;

pub mod icons;

/// The file with the feeds, one on each line, so that a line can be removed alone.
pub const FEEDS: &str = include_str!("starter/catalogue.json");
/// The file with the topics, in the order in which they are shown.
pub const TOPICS: &str = include_str!("starter/topics.json");
/// The file with the day of the last check of all feeds, which `examples/catalogue.rs` writes.
const CHECKED: &str = include_str!("starter/checked.txt");

/// A short text in each language of the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub en: String,
    pub es: String,
    pub pt: String,
}

/// What an article can be about. `docs/taxonomy.md` has the rules.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topic {
    /// Never changes and is never used again, because labels will be stored under it.
    pub id: String,
    /// The topic above it. There are two levels.
    pub parent: Option<String>,
    pub name: Texts,
    /// In English. In phase 2 it is what the AI and the embedding compare an article with.
    pub definition: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogueFeed {
    /// Never changes, also when the feed moves.
    pub id: String,
    pub title: String,
    pub url: Url,
    /// Other addresses that the site itself leads to `url`. `docs/catalogue.md` says which may stand here.
    #[serde(default)]
    pub also: Vec<Url>,
    pub site: Url,
    pub description: Texts,
    /// The main one first, and at most two more.
    pub topics: Vec<String>,
    pub language: ReadingLanguage,
    /// Where it comes from, as in ISO 3166-1, when that matters to a reader.
    pub country: Option<String>,
    pub kind: Kind,
    pub rhythm: Rhythm,
    pub text: TextLength,
    /// Whether it is offered on the first run.
    pub first_run: bool,
    pub origin: ListOrigin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Also news agencies, broadcasters and news sites that were never printed.
    Newspaper,
    Magazine,
    Blog,
    Podcast,
    /// A university, museum, public body, company or project that writes about its own work.
    Institution,
    Newsletter,
    /// Written or chosen by many readers.
    Community,
}

/// How often a feed posts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Rhythm {
    ManyDaily,
    Daily,
    Weekly,
    Monthly,
    Rarely,
}

impl Rhythm {
    /// The rhythm of a feed that posts once in this time.
    pub fn of(gap: SignedDuration) -> Rhythm {
        match gap.as_hours() {
            ..=11 => Rhythm::ManyDaily,
            12..=59 => Rhythm::Daily,
            60..=263 => Rhythm::Weekly,
            264..=1_079 => Rhythm::Monthly,
            _ => Rhythm::Rarely,
        }
    }

    /// How long a feed may be silent before it counts as stopped. Long enough for a holiday.
    pub fn longest_silence(self) -> SignedDuration {
        let days = match self {
            Rhythm::ManyDaily => 10,
            Rhythm::Daily => 30,
            Rhythm::Weekly => 60,
            Rhythm::Monthly => 150,
            Rhythm::Rarely => 365,
        };
        SignedDuration::from_hours(24 * days)
    }
}

/// How much of an article the feed itself has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TextLength {
    Whole,
    /// The app loads the page of the article when it is opened.
    Excerpts,
}

/// The list of others that has this feed too. `docs/catalogue.md` has the licences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListOrigin {
    /// None that we took from: found by hand for feedstone.
    Own,
    AwesomeRssFeeds,
    AwesomeTechRss,
}

static PARSED_FEEDS: LazyLock<Vec<CatalogueFeed>> =
    LazyLock::new(|| serde_json::from_str(FEEDS).expect("a test reads the file"));
static PARSED_TOPICS: LazyLock<Vec<Topic>> =
    LazyLock::new(|| serde_json::from_str(TOPICS).expect("a test reads the file"));

/// All feeds, by their main topic and then by language.
pub fn feeds() -> &'static [CatalogueFeed] {
    &PARSED_FEEDS
}

/// All topics. Each one stands behind its parent.
pub fn topics() -> &'static [Topic] {
    &PARSED_TOPICS
}

/// The topic with this ID.
pub fn topic(id: &str) -> Option<&'static Topic> {
    static BY_ID: LazyLock<HashMap<&str, &Topic>> =
        LazyLock::new(|| topics().iter().map(|topic| (&*topic.id, topic)).collect());
    BY_ID.get(id).copied()
}

/// The topic of the first level that this one stands under. `None` for one of that level.
pub(crate) fn above(id: &str) -> Option<&'static str> {
    topic(id)?.parent.as_deref()
}

/// The start of the day on which the project last asked all feeds. Whatever is still in the
/// catalogue then worked, or had not failed for long.
pub fn checked() -> Timestamp {
    static DAY: LazyLock<Timestamp> = LazyLock::new(|| start_of(CHECKED));
    *DAY
}

fn start_of(day: &str) -> Timestamp {
    // Git on Windows may end the line with \r\n.
    let day: Date = day.trim().parse().expect("a test reads the file");
    let start = day
        .to_zoned_datetime(TimeZone::UTC)
        .expect("a test reads the file");
    start.timestamp()
}

/// The feed with this address, in any spelling that `page_key` takes for the same.
pub fn at_address(url: &Url) -> Option<&'static CatalogueFeed> {
    static BY_PAGE: LazyLock<HashMap<String, &CatalogueFeed>> = LazyLock::new(|| {
        feeds()
            .iter()
            .map(|feed| (page_key(&feed.url), feed))
            .collect()
    });
    BY_PAGE.get(&page_key(url)).copied()
}

/// The feed that its site leads this other address to. Only the catalogue says so, and never a feed
/// about itself. The other address can die alone, so it says nothing about whether the feed works.
pub fn leading_to(url: &Url) -> Option<&'static CatalogueFeed> {
    static BY_OTHER: LazyLock<HashMap<String, &CatalogueFeed>> = LazyLock::new(|| {
        feeds()
            .iter()
            .flat_map(|feed| feed.also.iter().map(move |url| (page_key(url), feed)))
            .collect()
    });
    BY_OTHER.get(&page_key(url)).copied()
}

/// The feed that has this address, or that its site leads this one to.
pub fn known_at(url: &Url) -> Option<&'static CatalogueFeed> {
    at_address(url).or_else(|| leading_to(url))
}

/// The feeds of the site that a link is on, in their order.
pub fn of_site(url: &Url) -> &'static [&'static CatalogueFeed] {
    static BY_SITE: LazyLock<HashMap<String, Vec<&CatalogueFeed>>> = LazyLock::new(|| {
        let mut sites: HashMap<_, Vec<_>> = HashMap::new();
        for feed in feeds() {
            if let Some(site) = owner_key(&feed.site) {
                sites.entry(site).or_default().push(feed);
            }
        }
        sites
    });
    let feeds = owner_key(url).and_then(|site| BY_SITE.get(&site));
    feeds.map(Vec::as_slice).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_of_the_check_may_end_like_on_windows() {
        let start = "2026-12-28T00:00:00Z".parse().unwrap();
        for text in ["2026-12-28", "2026-12-28\n", "2026-12-28\r\n"] {
            assert_eq!(start_of(text), start, "{text:?}");
        }
    }

    #[test]
    fn no_two_feeds_have_the_same_page() {
        for feed in feeds() {
            assert_eq!(at_address(&feed.url), Some(feed));
            for other in &feed.also {
                assert_eq!(at_address(other), None, "{other}");
                assert_eq!(leading_to(other), Some(feed), "{other}");
            }
        }
    }
}
