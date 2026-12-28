//! The lists of feeds that come with the app.

use std::sync::LazyLock;

use serde::Deserialize;
use url::Url;

use crate::settings::ReadingLanguage;

/// The topics of the lists, in the order in which they are shown.
pub const TOPICS: [&str; 8] = [
    "programming",
    "web",
    "ai",
    "security",
    "linux",
    "tech_news",
    "science",
    "space",
];

/// A feed that the user gets for choosing its topic and reading its language.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct StarterFeed {
    /// One of [`TOPICS`].
    pub topic: &'static str,
    pub language: ReadingLanguage,
    pub title: &'static str,
    pub url: Url,
}

static FEEDS: LazyLock<Vec<StarterFeed>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("starter/lists.json")).expect("a test reads the file")
});

/// All feeds of the lists, by topic. `examples/starters.rs` checks that they still answer.
pub fn starter_feeds() -> &'static [StarterFeed] {
    &FEEDS
}
