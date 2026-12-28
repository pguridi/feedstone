//! The catalogue: feeds by topic, for browsing and for suggestions. `docs/catalogue.md` says how it
//! is made, and `examples/catalogue.rs` checks that its feeds still answer.

use std::sync::LazyLock;

use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::settings::ReadingLanguage;

/// The file with the feeds, one on each line, so that a line can be removed alone.
pub const FEEDS: &str = include_str!("starter/catalogue.json");
/// The file with the topics, in the order in which they are shown.
pub const TOPICS: &str = include_str!("starter/topics.json");

/// A short text in each language of the app.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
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
