//! The lists of feeds that come with the app. Whether they answer is checked by hand, with
//! `examples/starters.rs`.

use std::collections::HashSet;

use feedstone_core::settings::ReadingLanguage;
use feedstone_core::sources::{Resolution, Sources, looks_private};
use feedstone_core::starter::{TOPICS, starter_feeds};

#[test]
fn each_topic_has_feeds_in_each_language() {
    let topics: Vec<_> = starter_feeds().iter().map(|feed| feed.topic).collect();
    let mut shown = topics.clone();
    shown.dedup();
    assert_eq!(shown, TOPICS);
    for topic in TOPICS {
        let feeds: Vec<_> = starter_feeds()
            .iter()
            .filter(|feed| feed.topic == topic)
            .collect();
        assert!((2..=6).contains(&feeds.len()), "{topic}: {}", feeds.len());
        for language in [
            ReadingLanguage::En,
            ReadingLanguage::Es,
            ReadingLanguage::Pt,
        ] {
            let has = feeds.iter().any(|feed| feed.language == language);
            assert!(has, "{topic} has nothing in {language:?}");
        }
    }
}

#[test]
fn each_address_is_a_public_feed_and_is_there_once() {
    let sources = Sources::built_in();
    let mut addresses = HashSet::new();
    for feed in starter_feeds() {
        assert_eq!(feed.url.scheme(), "https", "{}", feed.url);
        assert!(!looks_private(&feed.url), "{}", feed.url);
        assert!(addresses.insert(&feed.url), "{}", feed.url);
        // It is asked as it is, and not taken for a link to something else.
        let Some((_, Resolution::Feed(found))) = sources.resolve(&feed.url) else {
            panic!("{} is no feed", feed.url);
        };
        assert_eq!(found, feed.url);
        let host = feed.url.host_str().unwrap_or_default();
        assert!(!host.ends_with("youtube.com"), "YouTube is paused");
    }
}

#[test]
fn each_feed_has_a_title() {
    let mut titles = HashSet::new();
    for feed in starter_feeds() {
        assert_eq!(feed.title, feed.title.trim());
        assert!(!feed.title.is_empty() && feed.title.chars().count() <= 60);
        assert!(titles.insert(feed.title), "{} is there twice", feed.title);
    }
}
